use anyhow::{bail, Context, Result};
use base64::Engine;
use ring::digest;
use ring::signature;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use subtle::ConstantTimeEq;

const MAGIC: &[u8; 8] = b"ENCOREUP";
const VERSION: u8 = 1;
const HEADER_LEN: usize = 128;
const METADATA_START: usize = 8;
const METADATA_END: usize = 60;
const SIGNATURE_START: usize = 60;
const SIGNATURE_END: usize = 124;
const SIGNATURE_DOMAIN: &[u8] = b"ENCORE UPDATE PACKAGE v1\0";
const VERIFY_KEY_B64: &str = "7th6lDABtzgGChCyMtu1nLT3nduCVi8neYJw+iWVRIo=";
pub const SEQUENCE_PATH: &str = "/lsync/encore/update_sequence";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ArtifactKind {
    EncoreBinary = 1,
    RootfsSquashFs = 2,
}

#[derive(Clone, Copy)]
enum SequencePolicy {
    Newer,
    Installed,
}

#[derive(Debug)]
pub struct VerifiedPackage<'a> {
    pub sequence: u64,
    pub payload: &'a [u8],
}

fn decode_verify_key() -> Result<Vec<u8>> {
    let key = base64::engine::general_purpose::STANDARD
        .decode(VERIFY_KEY_B64)
        .context("decode embedded firmware update public key")?;
    if key.len() != signature::ED25519_PUBLIC_KEY_LEN {
        bail!("embedded firmware update public key has invalid length");
    }
    Ok(key)
}

fn artifact_id(kind: ArtifactKind) -> u8 {
    kind as u8
}

fn signed_message(metadata: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(SIGNATURE_DOMAIN.len() + metadata.len());
    message.extend_from_slice(SIGNATURE_DOMAIN);
    message.extend_from_slice(metadata);
    message
}

fn parse_header(
    header: &[u8],
    expected_len: Option<u64>,
    expected_kind: ArtifactKind,
    public_key: &[u8],
) -> Result<(u64, usize)> {
    if header.len() < HEADER_LEN {
        bail!("update package is too small");
    }
    if &header[..8] != MAGIC {
        bail!("not a signed Encore update package");
    }
    if header[8] != VERSION {
        bail!("unsupported update package version");
    }
    if header[9] != artifact_id(expected_kind) {
        bail!("update package has the wrong artifact type");
    }
    if header[10..12] != [0, 0] || header[124..HEADER_LEN] != [0, 0, 0, 0] {
        bail!("update package header is malformed");
    }

    let sequence = u64::from_le_bytes(header[12..20].try_into().unwrap());
    let payload_len = u64::from_le_bytes(header[20..28].try_into().unwrap());
    if payload_len == 0 {
        bail!("update package has an empty payload");
    }
    let actual_len = expected_len.context("update package length is unavailable")?;
    let expected_total = (HEADER_LEN as u64)
        .checked_add(payload_len)
        .context("update package length overflows")?;
    if actual_len != expected_total {
        bail!("update package length does not match its signed header");
    }
    let payload_len = usize::try_from(payload_len).context("update payload is too large")?;

    signature::UnparsedPublicKey::new(&signature::ED25519, public_key)
        .verify(
            &signed_message(&header[METADATA_START..METADATA_END]),
            &header[SIGNATURE_START..SIGNATURE_END],
        )
        .map_err(|_| anyhow::anyhow!("update package signature is invalid"))?;

    Ok((sequence, payload_len))
}

fn current_sequence(path: &Path) -> Result<u64> {
    match std::fs::read_to_string(path) {
        Ok(value) => value
            .trim()
            .parse::<u64>()
            .context("stored update sequence is invalid"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e).context("read installed update sequence"),
    }
}

fn verify_sequence(sequence: u64, sequence_path: &Path, policy: SequencePolicy) -> Result<()> {
    let current = current_sequence(sequence_path)?;
    match policy {
        SequencePolicy::Newer if sequence <= current => {
            bail!("update package is not newer than the installed sequence");
        }
        SequencePolicy::Installed if sequence != current => {
            bail!("installed update package does not match the active sequence");
        }
        _ => {}
    }
    Ok(())
}

fn verify_package_bytes_with_key<'a>(
    bytes: &'a [u8],
    expected_kind: ArtifactKind,
    sequence_path: &Path,
    public_key: &[u8],
) -> Result<VerifiedPackage<'a>> {
    let (sequence, payload_len) =
        parse_header(bytes, Some(bytes.len() as u64), expected_kind, public_key)?;
    verify_sequence(sequence, sequence_path, SequencePolicy::Newer)?;

    let payload = &bytes[HEADER_LEN..HEADER_LEN + payload_len];
    let digest = digest::digest(&digest::SHA256, payload);
    if bytes[28..60].ct_eq(digest.as_ref()).unwrap_u8() == 0 {
        bail!("update payload checksum is invalid");
    }

    Ok(VerifiedPackage { sequence, payload })
}

pub fn verify_package_bytes<'a>(
    bytes: &'a [u8],
    expected_kind: ArtifactKind,
    sequence_path: &Path,
) -> Result<VerifiedPackage<'a>> {
    let public_key = decode_verify_key()?;
    verify_package_bytes_with_key(bytes, expected_kind, sequence_path, &public_key)
}

pub fn verify_and_extract_file(
    package_path: &Path,
    output_path: &Path,
    expected_kind: ArtifactKind,
    sequence_path: &Path,
) -> Result<u64> {
    verify_and_extract_file_with_policy(
        package_path,
        output_path,
        expected_kind,
        sequence_path,
        SequencePolicy::Newer,
    )
}

pub fn verify_installed_file(
    package_path: &Path,
    output_path: &Path,
    expected_kind: ArtifactKind,
    sequence_path: &Path,
) -> Result<u64> {
    verify_and_extract_file_with_policy(
        package_path,
        output_path,
        expected_kind,
        sequence_path,
        SequencePolicy::Installed,
    )
}

fn verify_and_extract_file_with_policy(
    package_path: &Path,
    output_path: &Path,
    expected_kind: ArtifactKind,
    sequence_path: &Path,
    sequence_policy: SequencePolicy,
) -> Result<u64> {
    let public_key = decode_verify_key()?;
    let mut input = File::open(package_path).context("open update package")?;
    let file_len = input.metadata().context("stat update package")?.len();
    let mut header = [0u8; HEADER_LEN];
    input
        .read_exact(&mut header)
        .context("read update package header")?;
    let (sequence, payload_len) =
        parse_header(&header, Some(file_len), expected_kind, &public_key)?;
    verify_sequence(sequence, sequence_path, sequence_policy)?;

    let parent = output_path
        .parent()
        .context("update output path has no parent")?;
    std::fs::create_dir_all(parent).context("create update output directory")?;
    let tmp_path = output_path.with_extension("verified.tmp");
    let mut output = File::create(&tmp_path).context("create verified update output")?;
    let mut context = digest::Context::new(&digest::SHA256);
    let mut remaining = payload_len;
    let mut buffer = [0u8; 64 * 1024];
    while remaining > 0 {
        let read_len = remaining.min(buffer.len());
        input
            .read_exact(&mut buffer[..read_len])
            .context("read update package payload")?;
        context.update(&buffer[..read_len]);
        output
            .write_all(&buffer[..read_len])
            .context("write verified update payload")?;
        remaining -= read_len;
    }
    output.sync_all().context("sync verified update payload")?;

    if header[28..60].ct_eq(context.finish().as_ref()).unwrap_u8() == 0 {
        let _ = std::fs::remove_file(&tmp_path);
        bail!("update payload checksum is invalid");
    }

    std::fs::rename(&tmp_path, output_path).context("commit verified update payload")?;
    Ok(sequence)
}

pub fn commit_verified_package(
    package_path: &Path,
    expected_kind: ArtifactKind,
    sequence_path: &Path,
) -> Result<()> {
    let public_key = decode_verify_key()?;
    let mut input = File::open(package_path).context("open update package")?;
    let file_len = input.metadata().context("stat update package")?.len();
    let mut header = [0u8; HEADER_LEN];
    input
        .read_exact(&mut header)
        .context("read update package header")?;
    let (sequence, payload_len) =
        parse_header(&header, Some(file_len), expected_kind, &public_key)?;
    verify_sequence(sequence, sequence_path, SequencePolicy::Newer)?;

    let mut remaining = payload_len;
    let mut buffer = [0u8; 64 * 1024];
    let mut context = digest::Context::new(&digest::SHA256);
    while remaining > 0 {
        let read_len = remaining.min(buffer.len());
        input
            .read_exact(&mut buffer[..read_len])
            .context("read update package payload")?;
        context.update(&buffer[..read_len]);
        remaining -= read_len;
    }
    if header[28..60].ct_eq(context.finish().as_ref()).unwrap_u8() == 0 {
        bail!("update payload checksum is invalid");
    }

    commit_sequence(sequence, sequence_path)
}

pub fn commit_sequence(sequence: u64, sequence_path: &Path) -> Result<()> {
    let parent = sequence_path
        .parent()
        .context("update sequence path has no parent")?;
    std::fs::create_dir_all(parent).context("create update state directory")?;
    let tmp_path = sequence_path.with_extension("tmp");
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp_path)
        .context("create update sequence state")?;
    writeln!(file, "{sequence}").context("write update sequence state")?;
    file.sync_all().context("sync update sequence state")?;
    std::fs::rename(&tmp_path, sequence_path).context("commit update sequence state")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::KeyPair;

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "encore-update-package-{}-{}",
                std::process::id(),
                rand_tag()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    fn rand_tag() -> u128 {
        let mut bytes = [0u8; 16];
        ring::rand::SecureRandom::fill(&SystemRandom::new(), &mut bytes).unwrap();
        u128::from_le_bytes(bytes)
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn package(kind: ArtifactKind, sequence: u64, payload: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let rng = SystemRandom::new();
        let pkcs8 = signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let signer = signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let public_key = signer.public_key().as_ref().to_vec();
        let mut header = vec![0u8; HEADER_LEN];
        header[..8].copy_from_slice(MAGIC);
        header[8] = VERSION;
        header[9] = artifact_id(kind);
        header[12..20].copy_from_slice(&sequence.to_le_bytes());
        header[20..28].copy_from_slice(&(payload.len() as u64).to_le_bytes());
        header[28..60].copy_from_slice(digest::digest(&digest::SHA256, payload).as_ref());
        let signature = signer.sign(&signed_message(&header[METADATA_START..METADATA_END]));
        header[SIGNATURE_START..SIGNATURE_END].copy_from_slice(signature.as_ref());
        header.extend_from_slice(payload);
        (header, public_key)
    }

    #[test]
    fn update_public_key_is_pinned_base64_ed25519() {
        assert_eq!(
            decode_verify_key().unwrap().len(),
            signature::ED25519_PUBLIC_KEY_LEN
        );
    }

    #[test]
    fn unsigned_and_tampered_packages_are_rejected() {
        let temp = TempDir::new();
        let sequence = temp.0.join("sequence");
        let mut raw = vec![0x7f, b'E', b'L', b'F'];
        let (signed, key) = package(ArtifactKind::EncoreBinary, 1, &raw);
        assert!(
            verify_package_bytes_with_key(&raw, ArtifactKind::EncoreBinary, &sequence, &key)
                .is_err()
        );

        let mut bad_signature = signed.clone();
        bad_signature[SIGNATURE_START] ^= 1;
        assert!(verify_package_bytes_with_key(
            &bad_signature,
            ArtifactKind::EncoreBinary,
            &sequence,
            &key
        )
        .is_err());

        let mut tampered = signed;
        tampered[HEADER_LEN] ^= 1;
        assert!(verify_package_bytes_with_key(
            &tampered,
            ArtifactKind::EncoreBinary,
            &sequence,
            &key
        )
        .is_err());

        raw.push(0);
        assert!(
            verify_package_bytes_with_key(&raw, ArtifactKind::EncoreBinary, &sequence, &key)
                .is_err()
        );
    }

    #[test]
    fn rollback_and_wrong_kind_are_rejected() {
        let temp = TempDir::new();
        let sequence_path = temp.0.join("sequence");
        std::fs::write(&sequence_path, "5\n").unwrap();
        let (signed, key) = package(ArtifactKind::RootfsSquashFs, 5, b"hsqs-test");
        assert!(verify_package_bytes_with_key(
            &signed,
            ArtifactKind::RootfsSquashFs,
            &sequence_path,
            &key
        )
        .is_err());
        assert!(verify_package_bytes_with_key(
            &signed,
            ArtifactKind::EncoreBinary,
            &sequence_path,
            &key
        )
        .is_err());
    }

    #[test]
    fn installed_sequence_must_match_exactly() {
        let temp = TempDir::new();
        let sequence_path = temp.0.join("sequence");
        std::fs::write(&sequence_path, "7\n").unwrap();
        assert!(verify_sequence(7, &sequence_path, SequencePolicy::Installed).is_ok());
        assert!(verify_sequence(6, &sequence_path, SequencePolicy::Installed).is_err());
        assert!(verify_sequence(8, &sequence_path, SequencePolicy::Installed).is_err());
        assert!(verify_sequence(7, &sequence_path, SequencePolicy::Newer).is_err());
    }

    #[test]
    fn valid_signed_package_accepts_only_its_payload() {
        let temp = TempDir::new();
        let sequence_path = temp.0.join("sequence");
        let payload = b"verified update bytes";
        let (signed, key) = package(ArtifactKind::EncoreBinary, 3, payload);
        let verified = verify_package_bytes_with_key(
            &signed,
            ArtifactKind::EncoreBinary,
            &sequence_path,
            &key,
        )
        .unwrap();
        assert_eq!(verified.sequence, 3);
        assert_eq!(verified.payload, payload);
    }
}
