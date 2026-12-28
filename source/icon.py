# Draws the PC Stats icon: a gauge with a gradient arc on a dark rounded tile.
import math
from PIL import Image, ImageDraw
def lerp(a,b,t): return tuple(round(x+(y-x)*t) for x,y in zip(a,b))
def draw(n):
    S=8 if n<=64 else 4; N=n*S
    small=n<=24
    im=Image.new('RGBA',(N,N),(0,0,0,0))
    bg=Image.new('RGB',(1,N)); [bg.putpixel((0,y),lerp((44,52,84),(17,20,32),y/N)) for y in range(N)]
    mask=Image.new('L',(N,N),0); ImageDraw.Draw(mask).rounded_rectangle((0,0,N-1,N-1),N*.23,fill=255)
    im.paste(bg.resize((N,N)),(0,0),mask)
    d=ImageDraw.Draw(im)
    cx,cy=N/2,N*.54; R=N*(.33 if small else .32); w=N*(.15 if small else .105)/2
    def dot(a,r,c,rad=w): 
        x=cx+r*math.cos(math.radians(a)); y=cy+r*math.sin(math.radians(a)); d.ellipse((x-rad,y-rad,x+rad,y+rad),fill=c)
    for i in range(541): dot(135+i/2,R,(66,75,106))
    stops=[(45,212,191),(96,165,250),(167,139,250)]
    for i in range(391):
        t=i/390*2; k=min(int(t),1); dot(135+i/2,R,lerp(stops[k],stops[k+1],t-k))
    a=math.radians(330); L=R*.62; hw=N*(.075 if small else .05)
    tip=(cx+L*math.cos(a),cy+L*math.sin(a)); p=(-math.sin(a)*hw,math.cos(a)*hw)
    d.polygon([(cx+p[0],cy+p[1]),(cx-p[0],cy-p[1]),(tip[0]-p[0]*.3,tip[1]-p[1]*.3),(tip[0]+p[0]*.3,tip[1]+p[1]*.3)],fill=(241,243,250))
    h=hw*1.35; d.ellipse((cx-h,cy-h,cx+h,cy+h),fill=(241,243,250))
    return im.resize((n,n),Image.LANCZOS)
import struct
def save(path,sizes):
    # Written by hand because Pillow leaves out the 1-bit mask that Windows expects.
    blobs=[]
    for n in sizes:
        px=draw(n).transpose(Image.FLIP_TOP_BOTTOM); r,g,b,a=px.split()
        mask=bytes(((n+31)//32*4)*n)
        blobs.append(struct.pack('<IiiHHIIiiII',40,n,n*2,1,32,0,n*n*4+len(mask),0,0,0,0)+Image.merge('RGBA',(b,g,r,a)).tobytes()+mask)
    out=struct.pack('<3H',0,1,len(sizes)); at=6+16*len(sizes)
    for n,x in zip(sizes,blobs): out+=struct.pack('<4B2H2I',n%256,n%256,0,0,1,32,len(x),at); at+=len(x)
    open(path,'wb').write(out+b''.join(blobs))
save('app.ico',[16,20,24,32,40,48,64,256]); save('window.ico',[16,20,24,32,40,48])
sheet=Image.new('RGB',(620,280),(200,200,205)); x=10
for s in (256,64,48,32,24,16):
    i=draw(s); sheet.paste(i,(x,12),i); x+=s+14
sheet.save('sheet.png')
