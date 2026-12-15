import socket,json,sys,time
s=socket.create_connection(('127.0.0.1',6080));s.settimeout(20)
buf=b''
def recv():
    global buf
    while True:
        i=buf.find(b':')
        if i>0:
            n=int(buf[:i]);
            if len(buf)>=i+1+n:
                m=json.loads(buf[i+1:i+1+n]);buf=buf[i+1+n:];return m
        buf+=s.recv(65536)
def send(o):
    d=json.dumps(o).encode();s.sendall(str(len(d)).encode()+b':'+d)
def req(o,want=None):
    send(o)
    for _ in range(200):
        m=recv()
        if m.get('from')==o['to'] and (want is None or want in m): return m
print(recv())
tabs=req({'to':'root','type':'listTabs'},'tabs')
tab=tabs['tabs'][0];print('tab',tab.get('url'))
t=req({'to':tab['actor'],'type':'getTarget'},'frame')
con=t['frame']['consoleActor']
for expr in sys.argv[1:]:
    send({'to':con,'type':'evaluateJSAsync','text':expr})
    for _ in range(200):
        m=recv()
        if m.get('type')=='evaluationResult':
            r=m.get('result');ex=m.get('exceptionMessage')
            print('>>',expr[:60],'\n',json.dumps(r)[:1500] if r is not None else '',ex or '');break
