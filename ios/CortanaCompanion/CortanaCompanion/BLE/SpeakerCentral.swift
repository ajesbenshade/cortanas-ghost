import CoreBluetooth
import Foundation

struct NearbySpeaker: Identifiable {
    enum Connection { case available, connecting, connected }
    let id: UUID
    var name: String
    var rssi: Int
    var connection: Connection
}

@MainActor
final class SpeakerCentral: ObservableObject {
    @Published var speakers: [NearbySpeaker] = []
    @Published var bluetoothState: CBManagerState = .unknown
    @Published var selectedID: UUID?
    @Published var connection: NearbySpeaker.Connection = .available
    @Published var status: SpeakerStatus?
    @Published var networks: [WiFiNetwork] = []
    @Published var scanningWiFi = false
    @Published var provisioning = false
    @Published var result: ProvisionResult?
    @Published var error: String?

    private var driver: BluetoothDriver!
    private var scanGeneration = 0
    private var provisionGeneration = 0

    init() {
        driver = BluetoothDriver { [weak self] event in
            Task { @MainActor [weak self] in self?.handle(event) }
        }
    }

    func connect(_ id: UUID) {
        scanGeneration += 1
        provisionGeneration += 1
        scanningWiFi = false
        provisioning = false
        selectedID = id
        connection = .connecting
        status = nil
        networks = []
        result = nil
        error = nil
        driver.connect(id)
    }

    func reconnect() {
        if let id = selectedID { connect(id) }
    }

    func scanWiFi() {
        guard connection == .connected, !scanningWiFi else { return }
        scanningWiFi = true
        scanGeneration += 1
        let generation = scanGeneration
        error = nil
        send(ScanRequest(scan: true), to: CortanaBLEUUIDs.scan)
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: 30_000_000_000)
            guard let self, self.scanningWiFi, self.scanGeneration == generation else { return }
            self.scanningWiFi = false
            self.error = "Wi-Fi scan timed out. Try again."
        }
    }

    func provision(ssid: String, password: String, mode: ProvisionMode) {
        guard status?.provisioningAllowed == true, !provisioning, connection == .connected else { return }
        provisioning = true
        provisionGeneration += 1
        let generation = provisionGeneration
        result = nil
        error = nil
        send(ProvisionRequest(ssid: ssid, password: password, mode: mode), to: CortanaBLEUUIDs.provision)
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: 60_000_000_000)
            guard let self, self.provisioning, self.provisionGeneration == generation else { return }
            self.provisioning = false
            self.error = "Provisioning timed out. Check the speaker and try again."
        }
    }

    private func send<T: Encodable>(_ value: T, to characteristic: CBUUID) {
        do { driver.write(try JSONEncoder().encode(value), to: characteristic) }
        catch {
            scanningWiFi = false
            provisioning = false
            self.error = "Could not encode the request."
        }
    }

    private func handle(_ event: BluetoothDriver.Event) {
        switch event {
        case .state(let state):
            bluetoothState = state
            if state != .poweredOn {
                speakers = []
                connection = .available
                status = nil
                networks = []
                result = nil
                scanningWiFi = false
                provisioning = false
            }
        case .discovered(let id, let name, let rssi):
            let state: NearbySpeaker.Connection = selectedID == id ? connection : .available
            let speaker = NearbySpeaker(id: id, name: name, rssi: rssi, connection: state)
            if let index = speakers.firstIndex(where: { $0.id == id }) { speakers[index] = speaker }
            else { speakers.append(speaker) }
        case .connection(let id, let state):
            if let index = speakers.firstIndex(where: { $0.id == id }) { speakers[index].connection = state }
            guard selectedID == id else { return }
            connection = state
            if state == .available {
                status = nil
                networks = []
                result = nil
                scanningWiFi = false
                provisioning = false
            }
        case .message(let uuid, let data):
            do {
                let decoder = JSONDecoder()
                if uuid == CortanaBLEUUIDs.status {
                    status = try decoder.decode(SpeakerStatus.self, from: data)
                } else if uuid == CortanaBLEUUIDs.scan {
                    let scan = try decoder.decode(ScanResult.self, from: data)
                    networks = scan.networks
                    if !scan.scanning { scanningWiFi = false }
                } else if uuid == CortanaBLEUUIDs.result {
                    let value = try decoder.decode(ProvisionResult.self, from: data)
                    result = value
                    if value.status == .connecting { provisioning = true }
                    if value.status == .connected || value.status == .failed { provisioning = false }
                }
            } catch { self.error = "The speaker sent an invalid response." }
        case .error(let message):
            error = message
            scanningWiFi = false
            provisioning = false
        }
    }
}

private final class BluetoothDriver: NSObject, CBCentralManagerDelegate, CBPeripheralDelegate {
    enum Event {
        case state(CBManagerState)
        case discovered(UUID, String, Int)
        case connection(UUID, NearbySpeaker.Connection)
        case message(CBUUID, Data)
        case error(String)
    }

    private let queue = DispatchQueue(label: "CortanaCompanion.bluetooth")
    private let emit: (Event) -> Void
    private var central: CBCentralManager!
    private var peripherals: [UUID: CBPeripheral] = [:]
    private var current: CBPeripheral?
    private var characteristics: [CBUUID: CBCharacteristic] = [:]
    private var assemblers: [CBUUID: FrameAssembler] = [:]
    private var pendingSubscriptions = Set<CBUUID>()
    private var readQueue: [CBUUID] = []
    private var reading: CBUUID?
    private enum ReadPhase { case disabling, reading, enabling }
    private var readPhase: ReadPhase?
    private var readFrames = 0
    private var writes: [(CBCharacteristic, Data)] = []
    private var writing = false
    private var messageID: UInt8 = 0

    init(emit: @escaping (Event) -> Void) {
        self.emit = emit
        super.init()
        central = CBCentralManager(delegate: self, queue: queue)
    }

    func connect(_ id: UUID) {
        queue.async {
            guard let peripheral = self.peripherals[id], self.central.state == .poweredOn else {
                self.emit(.error("Speaker is unavailable. Scan again."))
                self.emit(.connection(id, .available))
                return
            }
            if let current = self.current, current.identifier != id {
                self.central.cancelPeripheralConnection(current)
            }
            self.clearSession()
            self.current = peripheral
            peripheral.delegate = self
            self.central.connect(peripheral)
        }
    }

    func write(_ data: Data, to uuid: CBUUID) {
        queue.async {
            guard let peripheral = self.current, peripheral.state == .connected,
                  let characteristic = self.characteristics[uuid], self.pendingSubscriptions.isEmpty else {
                self.emit(.error("Speaker is not ready. Reconnect and try again."))
                return
            }
            do {
                let frames = try FrameCodec.encode(data, id: self.messageID,
                                                   maxFrameSize: peripheral.maximumWriteValueLength(for: .withResponse))
                self.messageID &+= 1
                self.writes.append(contentsOf: frames.map { (characteristic, $0) })
                self.writeNext()
            } catch {
                self.emit(.error("Request is too large to send over Bluetooth."))
            }
        }
    }

    private func clearSession() {
        characteristics.removeAll()
        assemblers.removeAll()
        pendingSubscriptions.removeAll()
        readQueue.removeAll()
        reading = nil
        readPhase = nil
        readFrames = 0
        writes.removeAll()
        writing = false
    }

    private func writeNext() {
        guard !writing, !writes.isEmpty, let peripheral = current else { return }
        writing = true
        let (characteristic, frame) = writes.removeFirst()
        peripheral.writeValue(frame, for: characteristic, type: .withResponse)
    }

    private func readNext() {
        guard reading == nil, let peripheral = current else { return }
        guard !readQueue.isEmpty else {
            emit(.connection(peripheral.identifier, .connected))
            return
        }
        let uuid = readQueue.removeFirst()
        guard let characteristic = characteristics[uuid] else { readNext(); return }
        reading = uuid
        readFrames = 0
        readPhase = .disabling
        peripheral.setNotifyValue(false, for: characteristic)
    }

    private func finishRead(_ characteristic: CBCharacteristic, peripheral: CBPeripheral) {
        assemblers[characteristic.uuid] = nil
        readPhase = .enabling
        peripheral.setNotifyValue(true, for: characteristic)
    }

    func centralManagerDidUpdateState(_ central: CBCentralManager) {
        emit(.state(central.state))
        if central.state == .poweredOn {
            central.scanForPeripherals(withServices: [CortanaBLEUUIDs.service], options: nil)
        } else {
            clearSession()
            current = nil
            peripherals.removeAll()
        }
    }

    func centralManager(_ central: CBCentralManager, didDiscover peripheral: CBPeripheral,
                        advertisementData: [String: Any], rssi RSSI: NSNumber) {
        peripherals[peripheral.identifier] = peripheral
        let name = (advertisementData[CBAdvertisementDataLocalNameKey] as? String)
            ?? peripheral.name ?? "Cortana speaker"
        emit(.discovered(peripheral.identifier, name, RSSI.intValue))
    }

    func centralManager(_ central: CBCentralManager, didConnect peripheral: CBPeripheral) {
        guard current?.identifier == peripheral.identifier else { return }
        peripheral.discoverServices([CortanaBLEUUIDs.service])
    }

    func centralManager(_ central: CBCentralManager, didFailToConnect peripheral: CBPeripheral, error: Error?) {
        disconnected(peripheral, message: "Could not connect to the speaker.")
    }

    func centralManager(_ central: CBCentralManager, didDisconnectPeripheral peripheral: CBPeripheral, error: Error?) {
        disconnected(peripheral, message: "Speaker disconnected. Reconnect to continue.")
    }

    private func disconnected(_ peripheral: CBPeripheral, message: String) {
        guard current?.identifier == peripheral.identifier else { return }
        clearSession()
        current = nil
        emit(.connection(peripheral.identifier, .available))
        emit(.error(message))
    }

    private func fail(_ message: String, peripheral: CBPeripheral) {
        emit(.error(message))
        central.cancelPeripheralConnection(peripheral)
    }

    func peripheral(_ peripheral: CBPeripheral, didDiscoverServices error: Error?) {
        guard current?.identifier == peripheral.identifier else { return }
        guard error == nil, let service = peripheral.services?.first(where: { $0.uuid == CortanaBLEUUIDs.service }) else {
            fail("Provisioning service not found.", peripheral: peripheral)
            return
        }
        peripheral.discoverCharacteristics(CortanaBLEUUIDs.all, for: service)
    }

    func peripheral(_ peripheral: CBPeripheral, didDiscoverCharacteristicsFor service: CBService, error: Error?) {
        guard current?.identifier == peripheral.identifier else { return }
        guard error == nil, let found = service.characteristics else {
            fail("Could not discover provisioning characteristics.", peripheral: peripheral)
            return
        }
        for characteristic in found { characteristics[characteristic.uuid] = characteristic }
        guard CortanaBLEUUIDs.all.allSatisfy({ characteristics[$0] != nil }) else {
            fail("Speaker is missing provisioning characteristics.", peripheral: peripheral)
            return
        }
        pendingSubscriptions = Set([CortanaBLEUUIDs.status, CortanaBLEUUIDs.scan, CortanaBLEUUIDs.result])
        for uuid in pendingSubscriptions {
            peripheral.setNotifyValue(true, for: characteristics[uuid]!)
        }
    }

    func peripheral(_ peripheral: CBPeripheral, didUpdateNotificationStateFor characteristic: CBCharacteristic, error: Error?) {
        guard current?.identifier == peripheral.identifier else { return }
        let uuid = characteristic.uuid
        if pendingSubscriptions.contains(uuid) {
            guard error == nil, characteristic.isNotifying else {
                fail("Could not subscribe to speaker updates.", peripheral: peripheral)
                return
            }
            pendingSubscriptions.remove(uuid)
            if pendingSubscriptions.isEmpty {
                readQueue = [CortanaBLEUUIDs.status, CortanaBLEUUIDs.scan, CortanaBLEUUIDs.result]
                readNext()
            }
        } else if reading == uuid {
            guard error == nil else {
                fail("Could not configure speaker updates.", peripheral: peripheral)
                return
            }
            if readPhase == .disabling && !characteristic.isNotifying {
                assemblers[uuid] = nil
                readPhase = .reading
                peripheral.readValue(for: characteristic)
            } else if readPhase == .enabling && characteristic.isNotifying {
                reading = nil
                readPhase = nil
                readNext()
            } else {
                fail("Could not configure speaker updates.", peripheral: peripheral)
            }
        }
    }

    func peripheral(_ peripheral: CBPeripheral, didUpdateValueFor characteristic: CBCharacteristic, error: Error?) {
        guard current?.identifier == peripheral.identifier else { return }
        let uuid = characteristic.uuid
        if error != nil || characteristic.value == nil {
            assemblers[uuid] = nil
            if reading == uuid && readPhase == .reading { finishRead(characteristic, peripheral: peripheral) }
            emit(.error("Could not read a speaker update."))
            return
        }
        let frame = characteristic.value!
        var assembler = assemblers[uuid] ?? FrameAssembler()
        let message = assembler.receive(frame)
        assemblers[uuid] = assembler
        if let message = message { emit(.message(uuid, message)) }
        if reading == uuid && readPhase == .reading {
            readFrames += 1
            let bytes = [UInt8](frame)
            if bytes.count >= 3, bytes[0] == 0xC7, bytes[2] & 0x80 != 0, readFrames < 128 {
                peripheral.readValue(for: characteristic)
            } else {
                if message == nil {
                    assemblers[uuid] = nil
                    emit(.error("The speaker sent an incomplete response."))
                }
                finishRead(characteristic, peripheral: peripheral)
            }
        }
    }

    func peripheral(_ peripheral: CBPeripheral, didWriteValueFor characteristic: CBCharacteristic, error: Error?) {
        guard current?.identifier == peripheral.identifier else { return }
        writing = false
        if error != nil {
            writes.removeAll()
            emit(.error("Bluetooth write failed. Reconnect and try again."))
        } else { writeNext() }
    }
}
