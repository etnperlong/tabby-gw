# tabby-gw

Lightweight Rust gateway that bridges Tabby's WebSocket protocol to arbitrary
TCP targets (SSH, etc.).  Compatible with the Python reference gateway's
`hello / ready / connect / connected / error` control sequence.

---

## Features

- **Protocol compatible** — speaks the same `hello/ready/connect/connected/error`
  message flow as the official Python gateway; extension fields in client
  messages are ignored rather than rejected.
- **Static token auth** — token supplied via CLI flag, environment variable, or
  config file (`CLI > ENV > FILE` precedence).
- **`--no-auth` mode** — authentication can be disabled explicitly for trusted
  networks (a startup warning is logged).
- **Arbitrary `host:port`** — no whitelist; the client controls the target.
- **Full TLS** — server-side TLS via rustls; optional mutual TLS (client
  certificate verification) when a CA cert is configured.
- **Global outbound proxy** — route all target TCP dials through `socks5://`
  or `http://` proxy URLs, with optional `user:pass` authentication.
- **Configurable WebSocket path** — defaults to `/`, can be any path.

---

## Quick start

### No auth (trusted network only)

```sh
tabby-gw --no-auth
```

### Static token

```sh
# via flag
tabby-gw --token mysecrettoken

# via environment variable
TABBY_GW_TOKEN=mysecrettoken tabby-gw

# via config file
tabby-gw --config /etc/tabby-gw/config.toml
```

### Custom WebSocket path

```sh
tabby-gw --no-auth --ws-path /gateway
# clients connect to ws://host:9000/gateway
```

### TLS (server certificate only)

```sh
tabby-gw --token mysecrettoken \
         --tls-cert /etc/tabby-gw/server.crt \
         --tls-key  /etc/tabby-gw/server.key
# clients connect to wss://host:9000/
```

### Mutual TLS (client certificate required)

```sh
tabby-gw --token mysecrettoken \
         --tls-cert /etc/tabby-gw/server.crt \
         --tls-key  /etc/tabby-gw/server.key \
         --tls-ca   /etc/tabby-gw/ca.crt
```

### Route outbound traffic via SOCKS5 proxy

```sh
# all target host:port dials go through proxy 127.0.0.1:1080
tabby-gw --no-auth --proxy socks5://127.0.0.1:1080
```

### Route outbound traffic via HTTP CONNECT proxy (with auth)

```sh
tabby-gw --token mysecrettoken \
         --proxy http://alice:secret@proxy.corp.local:3128
```

### Docker Compose

Repository root includes `docker-compose.yaml`.

```sh
# start with default pulled image
docker compose up -d

# switch image/tag
TABBY_GW_IMAGE=etnperlong/tabby-gw:v1.2.3 docker compose up -d

# switch scenario config
TABBY_GW_CONFIG=/etc/tabby-gw/examples/06-proxy.toml docker compose up -d
```

---

## Download prebuilt binaries (Release)

You can download ready-to-run executables from this repository's **Releases** page.

Typical asset names are:

- Linux x64: `tabby-gw-Linux-musl-x86_64.tar.gz`
- Linux arm64: `tabby-gw-Linux-musl-arm64.tar.gz`
- macOS x64: `tabby-gw-macOS-x86_64.tar.gz`
- macOS arm64: `tabby-gw-macOS-arm64.tar.gz`
- Windows x64: `tabby-gw-Windows-msvc-x86_64.zip`
- Windows arm64: `tabby-gw-Windows-msvc-arm64.zip`

### Linux / macOS

```sh
# 1) Download the matching .tar.gz asset from Releases
# 2) Extract
tar -xzf tabby-gw-<platform>.tar.gz

# 3) Run
./tabby-gw --help

# Example start (trusted network only)
./tabby-gw --no-auth
```

### Windows (PowerShell)

```powershell
# 1) Download the matching .zip asset from Releases
# 2) Extract
Expand-Archive .\tabby-gw-<platform>.zip -DestinationPath .\tabby-gw

# 3) Run
.\tabby-gw\tabby-gw.exe --help

# Example start (trusted network only)
.\tabby-gw\tabby-gw.exe --no-auth
```

If you run with authentication enabled, provide a token:

```sh
./tabby-gw --token mysecrettoken
```

```powershell
.\tabby-gw\tabby-gw.exe --token mysecrettoken
```

---

## Config file format

```toml
[server]
host     = "0.0.0.0"   # default: 127.0.0.1
port     = 9000         # default: 9000
ws_path  = "/"          # default: /

[auth]
no_auth  = false        # default: false
token    = "changeme"   # required when no_auth = false

[tls]
certificate = "/etc/tabby-gw/server.crt"   # optional
private_key = "/etc/tabby-gw/server.key"   # optional
ca          = "/etc/tabby-gw/ca.crt"       # optional; enables mTLS

[proxy]
url = "socks5://127.0.0.1:1080"            # optional; also supports http://
```

Equivalent environment variable:

```sh
TABBY_GW_PROXY=socks5://127.0.0.1:1080
```

Example scenario configs:

- `examples/config/01-minimal.toml`
- `examples/config/02-no-auth.toml`
- `examples/config/03-token.toml`
- `examples/config/04-tls.toml`
- `examples/config/05-mtls.toml`
- `examples/config/06-proxy.toml`

---

## Protocol compatibility

The gateway implements the Tabby connection-gateway control protocol:

| Direction | Message | Fields |
|-----------|---------|--------|
| Server → Client | `hello` | `version`, `auth_required` |
| Client → Server | `hello` | `auth_token` (when required) |
| Server → Client | `ready` | — |
| Client → Server | `connect` | `host`, `port` |
| Server → Client | `connected` | — |
| Server → Client | `error` | `code`, `message` (optional) |

**Error codes** (must not be renamed for Python client compatibility):

| Code | Meaning |
|------|---------|
| `expected-hello` | First message was not a `hello` |
| `expected-auth-token` | Auth required but no token provided |
| `incorrect-auth-token` | Provided token is wrong |
| `expected-connect` | Second message was not a `connect` |
| `connection-failed` | TCP dial to target failed |

**Extension fields** in client messages are silently ignored, allowing future
protocol versions to add metadata without breaking this gateway.

---

## Security notes

- `--no-auth` is only safe inside a trusted private network; a warning is
  printed to the log at startup.
- Auth tokens are compared in constant time (via the `subtle` crate) to
  prevent timing side-channel attacks.
- Token values are never printed to logs or error output.
- Providing `--tls-cert` without `--tls-key` (or vice-versa) causes an
  immediate startup failure.

---

## Build

```sh
cargo build --release
```

Requires Rust stable (edition 2024).

---

## License

This project is licensed under the MIT License. See `LICENSE` for details.
