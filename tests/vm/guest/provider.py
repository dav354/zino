"""An identity provider for one browser scenario: provider.py WORK PORT.

It signs in whoever WORK/person names without asking. Standard library and openssl only.
"""

import base64
import hashlib
import json
import secrets
import ssl
import subprocess
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, quote, urlencode, urlsplit

WORK = Path(sys.argv[1])
PORT = int(sys.argv[2])
ISSUER = f"https://id.example:{PORT}"
KEY = WORK / "tls.key"
CODES = {}


def encode(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def openssl(*arguments, **options):
    return subprocess.run(
        ["openssl", *arguments], check=True, capture_output=True, **options
    ).stdout


def jwk():
    modulus = openssl("rsa", "-in", KEY, "-noout", "-modulus").decode()
    number = bytes.fromhex(modulus.strip().split("=")[1])
    return {"kty": "RSA", "kid": "lab", "use": "sig", "n": encode(number), "e": "AQAB"}


def token(claims):
    parts = ({"alg": "RS256", "kid": "lab"}, claims)
    message = ".".join(encode(json.dumps(part).encode()) for part in parts)
    signature = openssl("dgst", "-sha256", "-sign", KEY, input=message.encode())
    return f"{message}.{encode(signature)}"


class Provider(BaseHTTPRequestHandler):
    def answer(self, status, document):
        body = json.dumps(document).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        url = urlsplit(self.path)
        if url.path == "/.well-known/openid-configuration":
            return self.answer(
                200,
                {
                    "issuer": ISSUER,
                    "authorization_endpoint": f"{ISSUER}/authorize",
                    "token_endpoint": f"{ISSUER}/token",
                    "jwks_uri": f"{ISSUER}/keys",
                    "code_challenge_methods_supported": ["S256"],
                },
            )
        if url.path == "/keys":
            return self.answer(200, {"keys": [jwk()]})
        if url.path == "/authorize":
            return self.authorize(parse_qs(url.query))
        return self.answer(404, {})

    def authorize(self, query):
        asked = {name: values[0] for name, values in query.items()}
        code = secrets.token_hex(8)
        CODES[code] = asked
        back = urlencode({"code": code, "state": asked["state"]})
        self.send_response(303)
        self.send_header("Location", f"{asked['redirect_uri']}?{back}")
        self.end_headers()

    def do_POST(self):
        length = int(self.headers["Content-Length"])
        form = parse_qs(self.rfile.read(length).decode())
        secret = quote((WORK / "secret").read_text().strip(), safe="")
        basic = base64.b64decode(self.headers["Authorization"].split()[1]).decode()
        if basic != f"zino:{secret}":
            return self.answer(401, {"error": "invalid_client"})
        asked = CODES.pop(form["code"][0], None)
        verifier = form["code_verifier"][0].encode()
        challenge = encode(hashlib.sha256(verifier).digest())
        if asked is None or asked["code_challenge"] != challenge:
            return self.answer(400, {"error": "invalid_grant"})
        now = int(time.time())
        claims = {
            "iss": ISSUER,
            "aud": "zino",
            "nonce": asked["nonce"],
            "iat": now,
            "exp": now + 300,
            **json.loads((WORK / "person").read_text()),
        }
        return self.answer(200, {"id_token": token(claims)})

    def log_message(self, *_):
        """Addresses hold codes."""


context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(WORK / "tls.crt", KEY)
server = ThreadingHTTPServer(("127.0.0.1", PORT), Provider)
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
