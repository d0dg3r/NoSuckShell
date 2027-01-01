# Stand-in for evdev, so no test creates a real uinput device.
import subprocess
class ecodes: EV_KEY=1;BTN_LEFT=272;EV_REL=2;REL_X=0;REL_Y=1;BTN_RIGHT=273;REL_WHEEL=8
class UInput:
    def __init__(s,*a,**k): pass
    def write(s,t,c,v):
        if t==1: subprocess.run(["swaymsg",f"seat - cursor {'press' if v else 'release'} button{1 if c==272 else 3}"],stdout=-3)
    def syn(s): pass
    def close(s): pass
