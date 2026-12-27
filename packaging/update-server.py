# The releases of GridFlow for test-update.sh, over HTTPS and only for this computer. Usage:
#
#   update-server.py <folder> <channel> <version> <port, or 0 for any>
#
# <folder> has the certificate (server.crt, server.key), the signed lists `old.json` and `new.json`
# with their `.minisig`, and the package of the new version, `new.nupkg`. It writes there `port`, once
# it listens, and `requests`: what each program asked for. The file `state` says how it answers:
#
#   old       there is nothing newer than the first version
#   new       the new version
#   feed      a package with one other byte, and a list that has its SHA-256: only the signature is wrong
#   package   the same package, with the signed list
#   cut       half of the package, and then the connection ends
import hashlib
import json
import pathlib
import ssl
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
            body = (folder / f"{name}.minisig").read_bytes()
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


server = ThreadingHTTPServer(("127.0.0.1", port), Releases)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(folder / "server.crt", folder / "server.key")
server.socket = context.wrap_socket(server.socket, server_side=True)
(folder / "port").write_text(str(server.server_port))
server.serve_forever()
