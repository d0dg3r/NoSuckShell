# Keep a virtual pointer registered in headless sway. The fifo takes one command per line:
# a number scrolls, and `x,y` moves the pointer.
import os,socket,struct,time
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["XDG_RUNTIME_DIR"]+"/"+os.environ["WAYLAND_DISPLAY"])
def msg(o,op,b=b""): s.sendall(struct.pack("<II",o,(8+len(b))<<16|op)+b)
def st(t): b=t.encode()+b"\0"; return struct.pack("<I",len(b))+b+b"\0"*(-len(b)%4)
msg(1,1,struct.pack("<I",2)); msg(1,0,struct.pack("<I",3))
buf=b""; name=None; done=False
while not done:
    buf+=s.recv(65536)
    while len(buf)>=8:
        o,h=struct.unpack("<II",buf[:8]); n=h>>16
        if len(buf)<n: break
        b=buf[8:n]; buf=buf[n:]
        if o==2 and h&0xffff==0:
            g,l=struct.unpack("<II",b[:8])
            if b[8:8+l-1]==b"zwlr_virtual_pointer_manager_v1": name=g
        if o==3: done=True
msg(2,0,struct.pack("<I",name)+st("zwlr_virtual_pointer_manager_v1")+struct.pack("<II",1,4))
msg(4,0,struct.pack("<II",0,5))
print("ready",flush=True)
import select
f=os.environ["XDG_RUNTIME_DIR"]+"/scroll"; os.mkfifo(f); fd=os.open(f,os.O_RDWR)
while True:
    r,_,_=select.select([s,fd],[],[])
    if s in r and not s.recv(4096): break
    if fd in r:
        for line in os.read(fd,4096).split():
            ms=int(time.monotonic()*1000)&0xffffffff
            if b"," in line:
                x,y=map(int,line.split(b",")); msg(5,1,struct.pack("<IIIII",ms,x,y,1920,1400)); msg(5,4); continue
            n=int(line); d=1 if n>0 else -1
            for _ in range(abs(n)):
                ms=int(time.monotonic()*1000)&0xffffffff
                msg(5,5,struct.pack("<I",0)); msg(5,7,struct.pack("<IIii",ms,0,d*15*256,d)); msg(5,4); time.sleep(.02)
