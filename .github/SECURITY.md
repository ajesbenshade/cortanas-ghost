# Security

## Default Administrative Access

Encore does not ship a root password or a shared WiFi AP password.

- **SSH**: root password authentication is disabled. Shell access is available only
  when a public key is explicitly installed with
  `ENCORE_ROOT_SSH_PUBLIC_KEY_FILE` at firmware-build time.
- **WiFi AP**: AP mode does not start until a device-specific 8-63 character
  `network.ap_password` is configured through the USB dashboard or config API.
- **Recovery**: the USB dashboard at `http://10.55.55.1/` remains available for
  first boot and recovery without enabling a shared network credential.

Do not expose the device's management ports directly to the internet.

## TLS Certificates

Each speaker makes its own HTTPS certificate at first boot, so no certificate or key is shared between devices. A spare certificate and key are created on your machine when you build the firmware (`build/tls/`, see the [build guide](../docs/build-guide.md#tls-fallback-pair)). The speaker uses them only if it cannot make its own. They are never committed or published. Browsers do not trust either one until you install the speaker's CA from `/ca.crt`.

## Reporting Vulnerabilities

If you find a security issue, please
**do not open a public issue**. Instead, use GitHub's private vulnerability
reporting:

1. Go to the Security tab on this repository
2. Click "Report a vulnerability"
3. Describe the issue

You'll get a response within a few days.
