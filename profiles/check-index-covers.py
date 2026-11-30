"""Exercise actual full scans with sidecar additions, replacements and removals (untimed)."""
import os, pathlib, shutil, sqlite3, subprocess, sys, tempfile, time, wave

exe = pathlib.Path(sys.argv[1]).resolve()
icons = pathlib.Path(__file__).resolve().parents[1] / 'src-tauri/icons'
with tempfile.TemporaryDirectory(prefix='player-index-covers-') as tmp:
    root = pathlib.Path(tmp); music = root/'music'
    for i, folder in enumerate(['a','a','b']):
        d = music/folder; d.mkdir(parents=True,exist_ok=True)
        with wave.open(str(d/f'{i}.wav'),'wb') as w:
            w.setparams((1,2,44100,0,'NONE','not compressed')); w.writeframes(bytes([i,0])*44100)
    art = music/'a'/'cover.png'
    for phase in range(2):
        app = subprocess.Popen([exe],env={**os.environ,'INDEX_BENCH_ROOT':tmp,'TRACY_PORT':'8088'})
        try:
            for i, mode in enumerate(['cold','unchanged'], 2*phase):
                if i in (1,2):
                    shutil.copyfile(icons/('32x32.png' if i==1 else '128x128.png'),art); os.utime(art,(1700000000+i,)*2)
                if i==3: art.unlink()
                (root/mode).touch(); done=root/f'{mode}.ns'; end=time.monotonic()+15
                while not done.exists():
                    assert app.poll() is None and time.monotonic()<end; time.sleep(.02)
                db=sqlite3.connect(music/'app.db'); rows=db.execute('select cover_hash,cover_source_path from tracks order by path').fetchall(); db.close()
                assert len(rows)==3 and rows[2]==(None,None),rows
                if i in (0,3): assert rows[:2]==[(None,None)]*2,rows
                else:
                    h,source=rows[0]; assert h and source=='a/cover.png' and rows[0]==rows[1],rows
                    assert all((music/'.covers'/f'{h}-{s}.jpg').is_file() for s in (128,512))
                    if i==1: old=h
                    else: assert h!=old
        finally:
            app.terminate(); app.wait(timeout=10)
        for name in ['cold','unchanged','cold.ns','unchanged.ns']: (root/name).unlink()
print('PASS: absent, added, replaced and removed; shared album and unrelated folder')
