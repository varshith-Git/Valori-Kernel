# Authentication & Security

## Enabling Authentication

By default, `valori-node` runs without authentication for local development. To enable it:

```bash
export VALORI_AUTH_TOKEN="$(openssl rand -hex 32)"
cargo run --release -p valori-node
```

Any request without a matching `Authorization: Bearer <token>` header is rejected with 401.

## Connecting with Authentication

```python
from valoricore.remote import SyncRemoteClient

client = SyncRemoteClient("http://localhost:3000", token="your-secure-secret-token")

# All calls now include Authorization: Bearer <token>
client.health()
client.insert([0.1, 0.2, 0.3])
```

The `token` parameter sets `Authorization: Bearer <value>` on every request.

## Scoped API Keys

`POST /v1/keys` can mint scoped bearer tokens. Use `scope` for the broad
permission tier (`read_only`, `read_write`, or `admin`). For one-off
automation, pass `ttl_seconds` to make the key expire automatically and
`restricted_to_route` in the exact form `"METHOD /path"` to bind it to one
route. For project-scoped operations, pass `restricted_to_project_id` and
send the same id as the `x-valori-project-id` request header; the worker
rejects the key when the header is missing or different.

Example for project deletion cleanup:

```json
{
  "scope": "admin",
  "ttl_seconds": 300,
  "restricted_to_route": "DELETE /v1/storage/project-data",
  "restricted_to_project_id": "00000000-0000-0000-0000-00000000d001",
  "description": "project-deletion cleanup"
}
```

The destructive project-data deletion route deliberately does not accept the
legacy `VALORI_AUTH_TOKEN` directly. Use the long-lived token only to mint the
short-lived, route- and project-restricted key, then call the deletion route
with that one-off key.

## curl example

```bash
curl -H "Authorization: Bearer your-secure-secret-token" \
     http://localhost:3000/health
```

## Security best practices

1. **HTTPS in production** — put `valori-node` behind a TLS-terminating reverse proxy (Nginx, AWS ALB, Cloudflare). The node speaks plain HTTP.
2. **Key rotation** — restart `valori-node` with a new `VALORI_AUTH_TOKEN` value. Existing connections are severed; clients must re-authenticate.
3. **Network isolation** — run Valori inside a VPC or private subnet, accessible only from your application tier. Auth is defence-in-depth, not a perimeter.
4. **mTLS for cluster** — inter-node Raft traffic can be protected with `VALORI_TLS_CA` / `VALORI_TLS_CERT` / `VALORI_TLS_KEY`. See [CLUSTER.md](./CLUSTER.md).
