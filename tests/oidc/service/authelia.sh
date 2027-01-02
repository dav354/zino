#!/usr/bin/env bash
# Run Authelia behind the proxy of the lab: authelia.sh WORK.
set -euo pipefail

work=$1
home=$work/authelia
secret() { od -An -N32 -tx1 /dev/urandom | tr -d ' \n'; }
digest() { authelia crypto hash generate "$1" --password "$(<"$2")" | sed 's/^Digest: //'; }
person() {
    printf '  %s:\n    displayname: %s\n    password: "%s"\n    email: %s\n    groups: [%s]\n' \
        "$1" "$1" "$(digest argon2 "$work/$1.password")" "$2" "$3"
}
if [[ ! -d $home ]]; then
    mkdir "$home"
    {
        echo 'users:'
        person chief chief@lab.invalid nas-admins
        person viewer shared@lab.invalid nas-viewers
        person stranger shared@lab.invalid ''
        person outsider outsider@lab.invalid nas-other
    } >"$home/users.yml"
    openssl genrsa -out "$home/oidc.key" 2048 2>/dev/null
    cat >"$home/configuration.yml" <<END
server:
  address: tcp://127.0.0.1:$(<"$work/provider.port")
log:
  level: info
identity_validation:
  reset_password:
    jwt_secret: $(secret)
authentication_backend:
  file:
    path: $home/users.yml
access_control:
  default_policy: one_factor
session:
  secret: $(secret)
  cookies:
    - domain: 127.0.0.1
      authelia_url: $(<"$work/origin")
storage:
  encryption_key: $(secret)
  local:
    path: $home/db.sqlite3
notifier:
  disable_startup_check: true
  filesystem:
    filename: $home/notifications.txt
identity_providers:
  oidc:
    hmac_secret: $(secret)
    jwks:
      - key: |
$(sed 's/^/          /' "$home/oidc.key")
    claims_policies:
      zino:
        id_token: [groups, preferred_username, name]
    clients:
      - client_id: zino
        client_name: Zino
        client_secret: '$(digest pbkdf2 "$work/credentials/oidc")'
        redirect_uris: ["$(<"$work/redirect")"]
        scopes: [openid, profile, groups]
        claims_policy: zino
        authorization_policy: one_factor
        consent_mode: implicit
        require_pkce: true
        pkce_challenge_method: S256
        token_endpoint_auth_method: client_secret_basic
END
fi
exec authelia --config "$home/configuration.yml"
