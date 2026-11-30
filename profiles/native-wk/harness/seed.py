import sqlite3,time,pathlib
root=pathlib.Path.home()/'Library/Application Support/org.local.wkplayerbench/data'; db=root/'app.db'; deadline=time.monotonic()+120
while time.monotonic()<deadline:
 if db.exists():
  c=sqlite3.connect(db,timeout=10)
  try:
   if c.execute('select count(*) from tracks').fetchone()[0]==3000:break
  except sqlite3.Error:pass
  c.close()
 time.sleep(.25)
else:raise RuntimeError('fixture startup timeout')
with c:
 i=c.execute("insert into playlists(name) values ('Bench Playlist')").lastrowid
 c.execute('insert into playlist_tracks(playlist_id,track_id,position) select ?,id,row_number() over(order by path) from tracks order by path limit 50',(i,))
print('fixture seeded',db)
