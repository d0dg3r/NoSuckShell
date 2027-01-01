# A minimal input method for headless sway. It composes the first text and then commits the second:
# input_method.py <composing text> <committed text> [seconds between them]
import os,socket,struct,sys,time
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["XDG_RUNTIME_DIR"]+"/"+os.environ["WAYLAND_DISPLAY"])
s.settimeout(10)
def msg(o,op,b=b""): s.sendall(struct.pack("<II",o,(8+len(b))<<16|op)+b)
def st(t): b=t.encode()+b"\0"; return struct.pack("<I",len(b))+b+b"\0"*(-len(b)%4)
buf=b""
def events():
    global buf
    while True:
        while len(buf)>=8:
            o,h=struct.unpack("<II",buf[:8]); n=h>>16
            if len(buf)<n: break
            b=buf[8:n]; buf=buf[n:]
            yield o,h&0xffff,b
        data=s.recv(65536)
        if not data: sys.exit("sway closed the connection")
        buf+=data
msg(1,1,struct.pack("<I",2)); msg(1,0,struct.pack("<I",3))
names={}
for o,op,b in events():
    if o==2 and op==0:
        g,l=struct.unpack("<II",b[:8]); names[b[8:8+l-1].decode()]=g
    if o==3: break
for new,name,version in ((4,"wl_seat",1),(5,"zwp_input_method_manager_v2",1)):
    msg(2,0,struct.pack("<I",names[name])+st(name)+struct.pack("<II",version,new))
msg(5,0,struct.pack("<II",4,6))
active=False; serial=0
try:
    for o,op,b in events():
        if o==6 and op==0: active=True
        if o==6 and op==1: active=False
        if o==6 and op==5:
            serial+=1
            if active: break
        if o==6 and op==6: sys.exit("another input method is running")
except TimeoutError:
    sys.exit("no text field accepts an input method")
composing,committed=sys.argv[1:3]
end=len(composing.encode())
msg(6,1,st(composing)+struct.pack("<ii",end,end)); msg(6,3,struct.pack("<I",serial))
print("composing",flush=True)
# A commit counts only with the number of the latest state, so that is followed while waiting.
until=time.monotonic()+(float(sys.argv[3]) if len(sys.argv)>3 else .5)
def state_changes():
    global serial,active
    while (left:=until-time.monotonic())>0:
        s.settimeout(left)
        try: o,op,b=next(stream)
        except (TimeoutError,StopIteration): return
        if o==6:
            if op==0: active=True
            if op==1: active=False
            if op==5: serial+=1
stream=events(); state_changes(); s.settimeout(10)
if not active: sys.exit("the text field was left while composing")
msg(6,0,st(committed)); msg(6,3,struct.pack("<I",serial))
msg(1,0,struct.pack("<I",7))
for o,op,b in events():
    if o==7: break
print("committed",flush=True)
