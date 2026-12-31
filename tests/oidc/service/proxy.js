// TLS in front of the provider of the lab, and a provider that lies on request.
//
// Usage: proxy.js WORK PORT. While WORK/fault names one, tokens come back altered: with a claim
// that is wrong but signed by a key that the provider seems to have, or with a damaged signature.
const crypto = require("node:crypto");
const fs = require("node:fs");
const http = require("node:http");
const https = require("node:https");

const [work, port] = process.argv.slice(2);
const read = (name) => fs.readFileSync(`${work}/${name}`, "utf8").trim();
const own = crypto.generateKeyPairSync("rsa", { modulusLength: 2048 });
const kid = "lab-proxy";

const claims = {
  // Proves that the key counts, so that only the claim is to blame below.
  none: {},
  audience: { aud: "another-client" },
  issuer: { iss: "https://elsewhere.invalid" },
  expired: { iat: 1_700_000_000, exp: 1_700_000_300 },
};

function alter(token, fault) {
  const [head, body, signature] = token.split(".");
  if (fault === "signature") {
    const first = signature[0] === "A" ? "B" : "A";
    return [head, body, first + signature.slice(1)].join(".");
  }
  if (!(fault in claims)) throw new Error(`unknown fault ${fault}`);
  const encode = (part) =>
    Buffer.from(JSON.stringify(part)).toString("base64url");
  const now = JSON.parse(Buffer.from(body, "base64url"));
  const message = [
    encode({ alg: "RS256", typ: "JWT", kid }),
    encode({ ...now, ...claims[fault] }),
  ].join(".");
  const signed = crypto.sign("sha256", message, own.privateKey);
  return `${message}.${signed.toString("base64url")}`;
}

function change(text) {
  const fault = fs.existsSync(`${work}/fault`) ? read("fault") : "";
  const document = JSON.parse(text);
  if (Array.isArray(document.keys)) {
    const jwk = own.publicKey.export({ format: "jwk" });
    document.keys.push({ ...jwk, kid, use: "sig", alg: "RS256" });
  } else if (document.id_token && fault) {
    document.id_token = alter(document.id_token, fault);
    console.error(`altered a token: ${fault}`);
  }
  return JSON.stringify(document);
}

https
  .createServer(
    { key: read("tls.key"), cert: read("tls.crt") },
    (request, response) => {
      const headers = {
        ...request.headers,
        "accept-encoding": "identity",
        "x-forwarded-proto": "https",
        "x-forwarded-host": request.headers.host,
        "x-forwarded-port": port,
        "x-forwarded-for": "127.0.0.1",
      };
      const target = {
        host: "127.0.0.1",
        port: read("provider.port"),
        method: request.method,
        path: request.url,
        headers,
      };
      const forward = http.request(target, (answer) => {
        const json = (answer.headers["content-type"] || "").startsWith(
          "application/json",
        );
        if (!json) {
          response.writeHead(answer.statusCode, answer.headers);
          answer.pipe(response);
          return;
        }
        const parts = [];
        answer.on("data", (part) => parts.push(part));
        answer.on("end", () => {
          const text = Buffer.concat(parts).toString();
          const body = Buffer.from(text ? change(text) : "");
          const { "transfer-encoding": _, ...kept } = answer.headers;
          response.writeHead(answer.statusCode, {
            ...kept,
            "content-length": body.length,
          });
          response.end(body);
        });
      });
      // Like a proxy whose provider is down.
      forward.on("error", () => response.writeHead(502).end());
      request.pipe(forward);
    },
  )
  .listen(Number(port), "127.0.0.1");
