from http.server import ThreadingHTTPServer,SimpleHTTPRequestHandler
from pathlib import Path
import subprocess,os,json
base=Path(__file__).resolve().parent
class Handler(SimpleHTTPRequestHandler):
 def do_POST(self):
  msg=json.loads(self.rfile.read(int(self.headers['content-length'])))
  if self.path=='/click':
   subprocess.run([base/'click',(base/'pid').read_text().strip(),str(msg['x']),str(msg['y']+720-msg['innerHeight'])],check=True)
  elif self.path=='/log':
   with (base/'rows.jsonl').open('a') as f: print(json.dumps(msg),file=f)
  self.send_response(204);self.end_headers()
os.chdir(base/'dist');ThreadingHTTPServer(('127.0.0.1',19472),Handler).serve_forever()
