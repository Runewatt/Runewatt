import json,sys
def rgb(h):
    h=h.lstrip('#'); return [int(h[i:i+2],16) for i in (0,2,4)]
def lum(c):
    def ch(v):
        s=v/255; return s/12.92 if s<=0.03928 else ((s+0.055)/1.055)**2.4
    r,g,b=rgb(c); return 0.2126*ch(r)+0.7152*ch(g)+0.0722*ch(b)
def cr(a,b):
    la,lb=lum(a),lum(b); return (max(la,lb)+0.05)/(min(la,lb)+0.05)
T=json.load(open(sys.argv[1]))
checks=[('ink','bg',4.5),('ink','surface',4.5),('ink','surface-2',4.5),('ink-muted','surface',4.5),('ink-muted','bg',4.5),
('accent-ink','accent',4.5),('accent','surface',3),('accent','bg',3),('on','surface',3),('focus','bg',3),('warn','surface',3),('danger','surface',3),
('state-heat','surface',3),('state-cool','surface',3),('state-open','surface',3),('state-locked','surface',3),('state-alarm','surface',3),('state-motion','surface',3)]
bad=0
for t in T:
    k=t['tokens']; out=[]
    for a,b,m in checks:
        if a not in k: continue
        r=cr(k[a],k[b]); 
        if r<m: out.append(f"{a}/{b}={r:.2f}<{m}"); bad+=1
    print(t['id'].ljust(10), t['scheme'].ljust(5), 'OK' if not out else ' '.join(out))
sys.exit(1 if bad else 0)
