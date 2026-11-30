"""python3 profiles/run-index-bench.py BASE_BINARY OPT_BINARY NEW_OUTPUT_DIR [PAIRS]"""
import array, csv, io, json, math, os, pathlib, socket, sqlite3, subprocess, sys, tempfile, time, wave

base, opt, output = map(lambda arg: pathlib.Path(arg).resolve(), sys.argv[1:4])
pairs = int(sys.argv[4]) if len(sys.argv) > 4 else 3
tracy = pathlib.Path(os.environ.get('TRACY_BIN', '/opt/homebrew/Cellar/tracy/0.13.1/bin'))
output.mkdir()
rows = []
with tempfile.TemporaryDirectory(prefix='player-index-pair-') as tmp:
    root = pathlib.Path(tmp)
    music = root / 'music'
    for i in range(120):
        folder = music / f'album-{i//10:02}'
        folder.mkdir(parents=True, exist_ok=True)
        samples = array.array('h', (int(3000 * math.sin(2*math.pi*(220+i)*j/44100)) for j in range(44100)))
        if sys.byteorder != 'little': samples.byteswap()
        with wave.open(str(folder / f'track-{i:03}.wav'), 'wb') as wav:
            wav.setparams((1,2,44100,0,'NONE','not compressed')); wav.writeframes(samples.tobytes())
    assert sum(p.stat().st_size for p in music.rglob('*.wav')) == 10589280
    for n in range(pairs):
        order = [('base', base), ('opt', opt)]
        for label, exe in (order if n % 2 == 0 else reversed(order)):
            env = dict(os.environ, TRACY_PORT='8086', INDEX_BENCH_ROOT=tmp)
            env.pop('INDEX_BENCH_SINGLE_TX', None)
            if os.environ.get('INDEX_BENCH_EXPERIMENT') == 'transaction' and label == 'opt':
                env['INDEX_BENCH_SINGLE_TX'] = '1'
            with socket.socket() as sock: sock.bind(('127.0.0.1',8086))
            with (root/'app.log').open('w') as log:
                app = subprocess.Popen([exe], env=env, stdout=log, stderr=log)
                try:
                    for mode in ('cold','unchanged'):
                        trace = output / f'{n+1}-{label}-{mode}.tracy'
                        with (root/'capture.log').open('w') as clog:
                            cap = subprocess.Popen([tracy/'tracy-capture','-a','127.0.0.1','-p','8086','-o',trace,'-s','4'], stdout=clog, stderr=clog)
                            try:
                                time.sleep(2)
                                assert app.poll() is None, (root/'app.log').read_text()
                                (root/mode).touch()
                                assert cap.wait(timeout=25)==0, (root/'capture.log').read_text()
                            finally:
                                if cap.poll() is None: cap.kill(); cap.wait()
                        export = subprocess.check_output([tracy/'tracy-csvexport',trace],text=True)
                        zones = list(csv.DictReader(io.StringIO(export)))
                        full, = [z for z in zones if z['name']=='library.index.full_async']; assert int(full['counts'])==1
                        files = sum(int(z['counts']) for z in zones if z['name']=='library.index.file'); assert files==120
                        with sqlite3.connect(music/'app.db') as db:
                            count, unique, covered = db.execute('select count(*),count(distinct file_hash),count(cover_hash) from tracks').fetchone()
                            assert (count,unique,covered)==(120,120,0)
                            state=db.execute('select path,file_hash,id from tracks order by path').fetchall()
                        db.close()
                        if mode=='cold': cold_state=state
                        else: assert cold_state==state
                        rows.append(dict(pair=n+1,variant=label,mode=mode,wall_ns=int((root/f'{mode}.ns').read_text()),full_ns=int(full['total_ns']),tracks=count,hashes=unique,covers=covered,zones=zones))
                        (output/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
                finally:
                    if app.poll() is None: app.terminate()
                    app.wait(timeout=10)
            for path in [*music.glob('app.db*'),*(root/m for m in ['cold','unchanged','cold.ns','unchanged.ns'])]: path.unlink()
