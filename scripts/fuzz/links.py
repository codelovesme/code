#!/usr/bin/env python3
# Code, https://github.com/codelovesme/code. Copyright 2026 Codelovesme. Code Language License.
"""Random programs of linked files: who answers, and who hears.

    scripts/fuzz/links.py CODE_BIN START COUNT

Each program is a few files that link each other with `link`, `link new` and
`use … for`, send to what they link and emit to their base. What it prints is
worked out here as well, from the rules, and has to be that interpreted and
compiled. Those that have no end, or use something in a circle, are refused by
Code and counted. Needs the `console` module installed."""
import concurrent.futures as cf
import os
import pathlib
import random
import subprocess
import sys
import tempfile

C,S,N=str(pathlib.Path(sys.argv[1]).resolve()),int(sys.argv[2]),int(sys.argv[3]); NAMES='p q r'.split(); CL='A B C'.split()
def resolve(files):
    gives={}
    for _ in range(12):
        inst={}; found={}
        def open_(key,f):
            if key in inst: return
            x=inst[key]=dict(f=f,n=0,heard=0,names={})
            for k,l in enumerate(files[f]['links']):
                a,j,new,uses=l['a'],l['j'],l['new'],l['uses']
                if (key,a) in gives and not new: to=gives[(key,a)]
                elif new: to=(key,k)
                else: to=('f',j)
                x['names'][a]=to
                # what is used for a file that is not linked after all is for nobody
                if new or (key,a) not in gives:
                  for mine,its in uses: found[(to,its)]=x['names'][mine]
                open_(to,j if to in(('f',j),(key,k)) else fileof(to,files))
        open_(('f',0),0)
        if found==gives: return inst
        gives=found
    return None
def fileof(key,files):
    if key[0]=='f': return key[1]
    return files[fileof(key[0],files)]['links'][key[1]]['j']
def make(seed):
    r=random.Random(seed); nf=r.randint(2,5)
    files=[dict(links=[],has=[c for c in CL if r.random()<.55],up=r.random()<.7) for i in range(nf)]
    for i in range(nf):
        for a in r.sample(NAMES,r.randint(0 if i else 1,3)):
            new=r.random()<.3 and i+1<nf
            files[i]['links'].append(dict(a=a,j=r.randrange(i+1,nf) if new or (i==0 and nf>1) else r.randrange(nf),new=new,uses=[]))
    news={l['j'] for x in files for l in x['links'] if l['new']}; taken=set()
    # what is opened inside a new one is in several too: only the main file and what is never below a `new` gives to a shared one
    for i in range(nf):
        for k,l in enumerate(files[i]['links']):
            if l['j']==0 or not k or r.random()<.4: continue
            for o in files[l['j']]['links']:
                if o['new'] or r.random()<.4: continue
                mine=r.choice(files[i]['links'][:k])['a']
                if not l['new']:
                    if i in news or (l['j'],o['a']) in taken: continue
                    taken.add((l['j'],o['a']))
                l['uses'].append((mine,o['a']))
    inst=resolve(files)
    if inst is None or len(inst)>40: return None
    for f in range(nf):
        ok=['this']+[l['a'] for l in files[f]['links']]
        files[f]['acts']={c:[(r.choice(CL),r.choice(ok)) if r.random()<.75 else ('Up','base') for _ in range(r.randint(0,3))] for c in files[f]['has']}
    top=[(r.choice(CL),r.choice([l['a'] for l in files[0]['links']]+['this'])) for _ in range(6)]
    def src(f):
        x=files[f]; o=[]
        for l in x['links']:
            o.append(f'link {"new " if l["new"] else ""}"{"main" if l["j"]==0 else "f%d"%l["j"]}.code" as {l["a"]}')
            o+=[f'    use {m} for {i}' for m,i in l['uses']]
        o+=['link "console.so" as out','n = 0','heard = 0','']
        for c in x['has']:
            o.append(f'{c} {{ d ∈ Number }} =>'); o.append('    n += 1'); o.append('    t = "%d%s$n"'%(f,c))
            o.append('    if d = 0, return Said { t = t }'); o.append('    e = d - 1')
            for k,(cc,to) in enumerate(x['acts'][c]):
                if to=='base': o.append('    emit Up { by = e } to base'); continue
                o.append(f'    v{k} ∈ Any = {cc} {{ d = e }}'); o.append(f'    send v{k} to {to} get g{k}')
                o.append(f'    if g{k} ∈ Exception, t += "!"'); o.append(f'    if g{k} ∈ Said, t += "($g{k}.t)"')
            o+=['    return Said { t = t }','']
        if x['up']: o+=['Up { by ∈ Number } =>','    heard += 1 + by','    return Done','']
        o+=['Last =>',f'    send Print {{ value = "f{f} $n $heard" }} to out','    return Done','']
        if f==0:
            for k,(c,to) in enumerate(top):
                o+= [f'w{k} ∈ Any = {c} {{ d = 2 }}',f'send w{k} to {to} get h{k}',f'if h{k} ∈ Exception, send Print {{ value = "none" }} to out',f'if h{k} ∈ Said, send Print {{ value = h{k}.t }} to out']
            o.append('emit Last')
        return '\n'.join(o)+'\n'
    def who(i,to): return i if to=='this' else inst[i]['names'][to]
    def ask(i,c,d):
        x=inst[i]; f=x['f']
        if c not in files[f]['has']: return None
        x['n']+=1; t=f"{f}{c}{x['n']}"
        if d==0: return t
        for cc,to in files[f]['acts'][c]:
            if to=='base':
                for b in inst.values():
                    if i in b['names'].values() and files[b['f']]['up']: b['heard']+=d
                continue
            a=ask(who(i,to),cc,d-1); t+='!' if a is None else f'({a})'
        return t
    want=[ask(who(('f',0),to),c,2) or 'none' for c,to in top]
    return [src(f) for f in range(nf)],want,sorted(f"f{x['f']} {x['n']} {x['heard']}" for x in inst.values())
def one(seed):
    made=make(seed)
    if made is None: return 'skip'
    fs,want,last=made
    with tempfile.TemporaryDirectory() as d:
        d=pathlib.Path(d)
        for i,s in enumerate(fs): (d/('main.code' if i==0 else f'f{i}.code')).write_text(s)
        a=subprocess.run([C,'run','--interpret','main.code'],cwd=d,capture_output=True,text=True,timeout=60); outs=[a]
        if 'no end to it' in a.stderr and '`use` changes' in a.stderr or 'is not linked yet when' in a.stderr or 'given in a circle' in a.stderr: return 'refused'
        b=subprocess.run([C,'build','--link','dynamic','main.code','-o','m'],cwd=d,capture_output=True,text=True,timeout=100)
        outs.append(subprocess.run(['./m'],cwd=d,capture_output=True,text=True,timeout=60,env={**os.environ,'CODE_CHECK_LEAKS':'1'}) if b.returncode==0 else b)
        for k,o in enumerate(outs):
            g=o.stdout.split('\n')[:-1]
            if g[:6]!=want or sorted(g[6:])!=last or o.returncode: return f'--- {seed} {"built" if k else "interpreted"} exit {o.returncode}\nwant {want} {last}\ngot {o.stdout!r} {o.stderr[:900]}\n'+'\n@@\n'.join(fs)
with cf.ThreadPoolExecutor(8) as ex:
    res=list(ex.map(one,range(S,S+N))); bad=[x for x in res if x and x not in('skip','refused')]
print(N,'programs,',res.count('skip'),'left out,',res.count('refused'),'refused,',len(bad),'wrong'); print('\n'.join(x[:4000] for x in bad[:1]))
sys.exit(bool(bad))
