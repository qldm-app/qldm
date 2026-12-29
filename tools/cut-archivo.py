# Creates the title fonts from the variable font Archivo: python cut-archivo.py <Archivo.ttf> <output
# folder>

import sys
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer
from fontTools import subset
src,out=sys.argv[1:3]
for w,style,name in((500,"Medium","Medium"),(600,"SemiBold","SemiBold")):
    f=TTFont(src); print({a.axisTag:(a.minValue,a.maxValue) for a in f["fvar"].axes}, f["head"].unitsPerEm)
    f=instancer.instantiateVariableFont(f,{"wdth":112,"wght":w})
    o=subset.Options(); o.layout_features=["kern","tnum","lnum","ccmp","locl","mark","mkmk"]; o.name_IDs=[0,1,2,3,4,5,6,13,14,16,17]; o.hinting=False
    s=subset.Subsetter(o); s.populate(unicodes=list(range(0x20,0x250))+[0x2013,0x2014,0x2018,0x2019,0x201c,0x201d,0x2026,0x20ac,0x2009,0x202f,0xa0,0x2212])
    s.subset(f)
    fam="Archivo QLDM"
    n=f["name"]; n.names=[r for r in n.names if r.nameID in(0,5,13,14)]
    for i,t in((1,fam+" "+name),(2,"Regular"),(3,"ArchivoQLDM-"+name),(4,fam+" "+name),(6,"ArchivoQLDM-"+name),(16,fam),(17,name)): n.setName(t,i,3,1,0x409)
    f["OS/2"].usWeightClass=w; f["OS/2"].usWidthClass=5
    f["OS/2"].fsSelection=(f["OS/2"].fsSelection&~0x21)|0x40
    if "STAT" in f: del f["STAT"]
    # Makes tabular digits the default.
    cm=f.getBestCmap(); gsub=f["GSUB"].table if "GSUB" in f else None
    if gsub:
        m={}
        for r in gsub.FeatureList.FeatureRecord:
            if r.FeatureTag=="tnum":
                for li in r.Feature.LookupListIndex:
                    for st in gsub.LookupList.Lookup[li].SubTable:
                        m.update(getattr(getattr(st,"ExtSubTable",st),"mapping",{}))
        print("tnum",{chr(c):m.get(g) for c,g in cm.items() if 48<=c<58})
        for t in f["cmap"].tables:
            for c in range(48,58):
                g=t.cmap.get(c)
                if g in m: t.cmap[c]=m[g]
    f.save(f"{out}/Archivo-{name}.ttf"); g=f["hmtx"]; print([g[f.getBestCmap()[c]][0] for c in range(48,58)])
