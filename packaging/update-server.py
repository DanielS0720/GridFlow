# The releases of GridFlow for test-update.sh, over HTTPS and only for this computer. Usage:
#
#   update-server.py <folder> <channel> <version> <port, or 0 for any>
#
# <folder> has the certificate (server.crt, server.key), the update key (update.id, its number, and
# update.seed, its secret half), the lists `old.json` and `new.json`, which it signs, and the package
# of the new version, `new.nupkg`. It writes there `port`, once it listens, and `requests`: what each
# program asked for. The file `state` says how it answers:
#
#   old       there is nothing newer than the first version
#   new       the new version
#   feed      a package with one other byte, and a list that has its SHA-256: only the signature is wrong
#   package   the same package, with the signed list
#   cut       half of the package, and then the connection ends
import base64
import hashlib
import json
import pathlib
import ssl
import socketserver
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

folder = pathlib.Path(sys.argv[1])
channel, version, port = sys.argv[2], sys.argv[3], int(sys.argv[4])
LIST = f"/latest/download/releases.{channel}.json"
PACKAGE = f"/download/v{version}/GridFlowApp-{version}-{channel}-full.nupkg"

package = (folder / "new.nupkg").read_bytes()
middle = len(package) // 2
tampered = package[:middle] + bytes([package[middle] ^ 1]) + package[middle + 1:]
tampered_list = json.loads((folder / "new.json").read_bytes())
for asset in tampered_list["Assets"]:
    asset["SHA256"] = hashlib.sha256(tampered).hexdigest().upper()


# Ed25519 (RFC 8032), because Python has none and the openssl of some machines cannot sign. It is slow
# and not safe against who can measure it: only for the throwaway keys of this test.
P = 2**255 - 19
ORDER = 2**252 + 27742317777372353535851937790883648493
D = -121665 * pow(121666, P - 2, P) % P
BASE = (
    15112221349535400772501151409588531511454012693041857206046113283949847762202,
    46316835694926478169428394003475163141307993866256225615783033603165251855960,
)


def add(a, b):
    (x1, y1), (x2, y2) = a, b
    both = D * x1 * x2 * y1 * y2 % P
    x = (x1 * y2 + x2 * y1) * pow(1 + both, P - 2, P) % P
    y = (y1 * y2 + x1 * x2) * pow(1 - both, P - 2, P) % P
    return x, y


def times_base(number):
    result, power = (0, 1), BASE
    while number:
        if number & 1:
            result = add(result, power)
        power = add(power, power)
        number >>= 1
    x, y = result
    return (y | (x & 1) << 255).to_bytes(32, "little")


def sha512(*parts):
    return hashlib.sha512(b"".join(parts)).digest()


def sign(message):
    digest = sha512((folder / "update.seed").read_bytes())
    secret = int.from_bytes(digest[:32], "little") & (2**254 - 8) | 2**254
    nonce = int.from_bytes(sha512(digest[32:], message), "little") % ORDER
    start = times_base(nonce)
    challenge = int.from_bytes(sha512(start, times_base(secret), message), "little")
    return start + ((nonce + challenge * secret) % ORDER).to_bytes(32, "little")


def minisig(name):
    """What `minisign -S` writes for a file."""
    signature = sign(hashlib.blake2b((folder / name).read_bytes()).digest())
    comment = f"file:{name}"
    return "\n".join([
        "untrusted comment: signature of a test",
        base64.b64encode(b"ED" + (folder / "update.id").read_bytes() + signature).decode(),
        f"trusted comment: {comment}",
        base64.b64encode(sign(signature + comment.encode())).decode(),
        "",
    ]).encode()


signatures = {name: minisig(name) for name in ("old.json", "new.json")}


class Server(ThreadingHTTPServer):
    def server_bind(self):
        # The one of HTTPServer also asks for the name of the address, which can take a minute on a Mac.
        socketserver.TCPServer.server_bind(self)


class Releases(BaseHTTPRequestHandler):
    def do_GET(self):
        state = (folder / "state").read_text().strip()
        with (folder / "requests").open("a") as requests:
            requests.write(f"{state} {self.path}\n")
        name = "old.json" if state == "old" else "new.json"
        length = None
        if self.path == LIST:
            body = json.dumps(tampered_list).encode() if state == "feed" else (folder / name).read_bytes()
        elif self.path == f"{LIST}.minisig":
            body = signatures[name]
        elif self.path == PACKAGE:
            body = tampered if state in ("feed", "package") else package
            if state == "cut":
                length, body = len(body), body[:middle]
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Length", str(length or len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


server = Server(("127.0.0.1", port), Releases)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(folder / "server.crt", folder / "server.key")
server.socket = context.wrap_socket(server.socket, server_side=True)
(folder / "port").write_text(str(server.server_address[1]))
server.serve_forever()
