from pathlib import Path
from PIL import Image,ImageDraw
import subprocess as sp,tempfile,struct,sys,io
icons=Path(sys.argv[1])
sizes=[16,20,24,28,32,40,48,56,64,80,96,128,256]
data={}
with tempfile.TemporaryDirectory() as temp:
 for n in sizes:
  p=Path(temp)/f'{n}.png'
  sp.run(['inkscape',str(icons/'absidian.svg'),f'--export-filename={p}',f'--export-width={n}',f'--export-height={n}'],check=True,capture_output=True)
  im=Image.open(p).convert('RGBA');assert im.size==(n,n) and im.getpixel((0,0))[3]==0
  out=io.BytesIO();im.save(out,format='PNG',optimize=True);data[n]=out.getvalue()
header=bytearray(struct.pack('<HHH',0,1,len(sizes)));off=6+16*len(sizes)
for n in sizes:
 b=data[n];header.extend(struct.pack('<BBBBHHII',n%256,n%256,0,0,1,32,len(b),off));off+=len(b)
(icons/'abcent.ico').write_bytes(header+b''.join(data.values()))
(icons/'abcent.png').write_bytes(data[256])
sheet=Image.new('RGB',(480,652),'#F3F4F7')
draw=ImageDraw.Draw(sheet)
for y,bg,fg,title in [(0,'#F3F4F7','#221C2D','Light'),(326,'#101018','#F2EFF8','Dark')]:
 draw.rectangle((0,y,479,y+325),fill=bg);draw.text((14,y+11),title,fill=fg)
 for n,x in [(16,21),(32,64),(64,119),(256,207)]:
  im=Image.open(io.BytesIO(data[n]));sheet.paste(im,(x,y+40+(256-n)//2),im);draw.text((x,y+302),f'{n} px',fill=fg)
sheet.save(sys.argv[2],optimize=True)
