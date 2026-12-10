"""A stand-in for Anthropic's usage API, for the parity harness.

Both implementations reach the API through the proxy HTTPS_PROXY names, so a
local CONNECT proxy can hand them to a local TLS endpoint that presents a
certificate for the API's host name, signed by a throwaway authority each is
told to trust (NODE_EXTRA_CA_CERTS). The bearer token a case's credentials
file holds names the scripted answer to give, and the case and side asking,
so the requests the two sides made can be compared afterwards.
"""
import json
import socket
import ssl
import subprocess
import threading
import time
from pathlib import Path

API_HOST = 'api.anthropic.com'


def make_certificates(directory: Path):
    """Creates a certificate authority and a certificate for the API host; returns (authority, chain, key)."""
    directory.mkdir(parents=True, exist_ok=True)
    authority, authority_key, chain, key, request = (directory / name for name in ('ca.pem', 'ca.key', 'server.pem', 'server.key', 'server.csr'))
    if not chain.exists() or subprocess.run(['openssl', 'x509', '-checkend', '3600', '-noout', '-in', str(chain)], capture_output=True).returncode:
        quiet = {'check': True, 'capture_output': True}
        subprocess.run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=ccstatusline parity test authority', '-keyout', str(authority_key), '-out', str(authority)], **quiet)
        subprocess.run(['openssl', 'req', '-newkey', 'rsa:2048', '-nodes', '-subj', f'/CN={API_HOST}', '-keyout', str(key), '-out', str(request)], **quiet)
        extensions = directory / 'san.cnf'
        extensions.write_text(f'subjectAltName=DNS:{API_HOST}\nbasicConstraints=CA:FALSE\nkeyUsage=digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\n')
        subprocess.run(['openssl', 'x509', '-req', '-in', str(request), '-CA', str(authority), '-CAkey', str(authority_key), '-CAcreateserial', '-days', '2', '-extfile', str(extensions), '-out', str(chain)], **quiet)
    return authority, chain, key


def json_answer(body, status='200 OK', headers=()):
    payload = body if isinstance(body, bytes) else json.dumps(body).encode()
    head = [f'HTTP/1.1 {status}', 'Content-Type: application/json', f'Content-Length: {len(payload)}', 'Connection: close', *headers]
    return '\r\n'.join(head).encode() + b'\r\n\r\n' + payload


def chunked_answer(body):
    payload = json.dumps(body).encode()
    middle = len(payload) // 2
    chunks = b''.join(b'%x\r\n%s\r\n' % (len(part), part) for part in (payload[:middle], payload[middle:]))
    return b'HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n' + chunks + b'0\r\n\r\n'


class FakeApi:
    """The proxy and the endpoint behind it. scenarios maps a name to a function of the
    request's arrival time (seconds) returning the raw response bytes, or to a number of
    seconds to stay silent."""

    def __init__(self, directory: Path, scenarios: dict):
        self.authority, chain, key = make_certificates(directory)
        self.scenarios = scenarios
        self.requests = {}
        self.guard = threading.Lock()
        self.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.tls.load_cert_chain(chain, key)
        self.listener = socket.create_server(('127.0.0.1', 0))
        self.port = self.listener.getsockname()[1]
        threading.Thread(target=self.accept, daemon=True).start()

    def accept(self):
        while True:
            connection, _ = self.listener.accept()
            threading.Thread(target=self.serve, args=(connection,), daemon=True).start()

    @staticmethod
    def read_head(stream):
        data = b''
        while b'\r\n\r\n' not in data:
            more = stream.recv(65536)
            if not more:
                break
            data += more
        return data.split(b'\r\n\r\n')[0].decode('latin-1')

    @staticmethod
    def describe(head):
        """A request head as its request line and its headers, names lowered and sorted."""
        lines = head.split('\r\n')
        return [lines[0]] + sorted(f'{name.strip().lower()}: {value.strip()}' for name, _, value in (line.partition(':') for line in lines[1:] if line))

    def serve(self, connection):
        try:
            connection.settimeout(20)
            # How long the proxy should hold the tunnel is between each client's library and the proxy.
            tunnel = [line for line in self.describe(self.read_head(connection)) if not line.startswith('proxy-connection:')]
            connection.sendall(b'HTTP/1.1 200 Connection Established\r\n\r\n')
            secure = self.tls.wrap_socket(connection, server_side=True)
            request = self.describe(self.read_head(secure))
            authorization = next((line for line in request if line.startswith('authorization: ')), '')
            token = authorization.rpartition(' ')[2]
            scenario, _, asker = token.partition('~')
            with self.guard:
                # The token is recorded as its scenario only, so both sides' requests can be equal.
                self.requests.setdefault(asker, []).append({'tunnel': tunnel, 'request': [line.replace(token, scenario) for line in request]})
            answer = self.scenarios.get(scenario)
            if isinstance(answer, (int, float)):
                time.sleep(answer)
            elif answer is not None:
                secure.sendall(answer(time.time()))
            secure.close()
        except (OSError, ssl.SSLError):
            pass
        finally:
            connection.close()

    def requests_of(self, asker):
        with self.guard:
            return self.requests.get(asker, [])
