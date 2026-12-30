"""Runs the scripts in docker/ for real: a host is started, backed up and put back.

tests/sandbox.sh runs it. The scripts work in copies of this folder in which the containers, the
images and the network have names of their own, so the live ones are left alone.
"""

import json
import re
import shutil
import subprocess
import sys
import threading
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

NAME = "projectlambda-deploy-test"
PORT = 7398
SITES , SITES_PORT = f"{NAME}-sites" , 7397
SITE = f"localhost:{SITES_PORT}"
ADDRESS = f"http://localhost:{PORT}"
sys.argv[ 1: ] , FOLDER = [ NAME , "" ] , Path( sys.argv[ 1 ] )

import container  # noqa: E402
from container import Browser , check , docker  # noqa: E402

container.ADDRESS = ADDRESS

PROJECT = Path( __file__ ).resolve().parent.parent
LEFT_OUT = [ ".git" , "target" , "data" , ".run" , "node_modules" , "secret.key*" ]
SETTINGS = f"""
address: {ADDRESS}
listen: {{port: {PORT}}}
sandboxes: {{memory: 2GB, cpu: 2, nested: {{memory: 0MB}}}}
docker: {{network: {NAME}, subnet: 172.31.28.0/24, gateway: 172.31.28.1}}
sites: {{port: {SITES_PORT}, requests: 100000}}
backups: {{to: {FOLDER / "drive"}}}
updating: {{check: 8s, free: 1GB}}
repos:
  test: {{folder: /app/data/test-repo}}
"""

SITE_OF_APP = f"""
sites:
  blog:
    address: http://{SITE}
    published_by: [test/lambdas/docs]
"""

# What makes a version broken: the file of the image, the line that stays, and what comes after it.
# Each is another way to find out, and none compiles the host again.
IN_HOST = """USER 0:0
RUN mv /app/host /app/real && printf '#!/bin/sh\\ncase "$1" in {what} esac\\nexec /app/real "$@"\\n' >/app/host && chmod 755 /app/host
USER 10001:10001
"""
HOST_FILE = ( "docker/Dockerfile" , "COPY --from=build /host /app/host\n" )
BROKEN = {
	"ends": ( *HOST_FILE , IN_HOST.format( what="serve) exit 1;;" ) ) ,
	"does not pass its check": ( *HOST_FILE , IN_HOST.format( what="try-live) echo it is broken >&2; exit 1;;" ) ) ,
	"never ends its check": ( *HOST_FILE , IN_HOST.format( what="try-live) sleep 600;;" ) ) ,
	"cannot run a lambda": (
		"docker/runner.Dockerfile" , "COPY --from=build /out/runner /app/runner\n" ,
		"USER 0:0\nRUN echo broken >/app/parts/vmlinux\n" ,
	) ,
	"answers an example in another way": (
		"docker/Dockerfile" , "COPY --from=test-files contract /build/tests/contract\n" ,
		"RUN sed -i 's/404/405/' /build/tests/contract/*.json\n" ,
	) ,
}  # fmt: skip


def environment():
	# The timer for the backups belongs to the live host, so there is no systemd here.
	path = f"{FOLDER / 'bin'}:/usr/local/bin:/usr/bin:/bin"
	return { "PATH": path , "HOME": str( Path.home() ) , "RCLONE_CONFIG": "/dev/null" }


def run( folder , *words , text="" ):
	"""Runs a script of a copy, and gives whether it worked, with everything that was said."""
	done = subprocess.run(
		words , cwd=folder , env=environment() , input=text , check=False , text=True ,
		stdout=subprocess.PIPE , stderr=subprocess.STDOUT , timeout=2400 ,
	)  # fmt: skip
	return done.returncode == 0 , done.stdout


def must( folder , *words , text="" ):
	worked , said = run( folder , *words , text=text )
	if not worked:
		raise SystemExit( f"{' '.join( words )}:\n{said[ -4000: ]}" )
	return said


def checkout( name ):
	"""A copy of the project, as after a clone."""
	folder = FOLDER / name
	shutil.copytree( PROJECT , folder , ignore=shutil.ignore_patterns( *LEFT_OUT ) )
	# Only the one of the host. Every lambda has one too.
	( folder / "config/config.yaml" ).unlink( missing_ok=True )
	names = folder / "docker/lib.sh"
	text , found = re.subn( r"(?m)^(container|image|runner|sites)=projectlambda" , rf"\1={NAME}" , names.read_text() )
	if found != 4:
		raise SystemExit( "docker/lib.sh gives the names in another way now" )
	names.write_text( text )
	return folder


def sign_in( folder ):
	return Browser( re.search( r"http\S+" , must( folder , "docker/host.sh" , "owner-link" ) )[ 0 ] )


def remove_containers():
	for name in ( f"{one}{end}" for one in ( NAME , f"{NAME}-runner" , SITES ) for end in ( "" , "-old" , "-previous" ) ):
		subprocess.run( [ "docker" , "rm" , "--force" , name ] , check=False , capture_output=True )


def clean_up():
	remove_containers()
	subprocess.run( [ "docker" , "network" , "rm" , NAME , SITES ] , check=False , capture_output=True )
	for image in ( NAME , f"{NAME}-runner" , SITES ):
		found = docker( "image" , "ls" , "--quiet" , image ).split()
		if found:
			subprocess.run( [ "docker" , "image" , "rm" , "--force" , *found ] , check=False , capture_output=True )


class Saver:
	"""A page that saves all the time, and tries again until it knows that a doc is there."""

	def __init__( self , browser ):
		self.browser , self.made , self.goes_on = browser , 0 , True
		self.longest = 0
		self.thread = threading.Thread( target=self.save , daemon=True )
		self.thread.start()

	def save( self ):
		while self.goes_on:
			start = time.monotonic()
			given = { "collection": "cards" , "id": f"saved-{self.made}" , "data": { "n": self.made } }
			while True:
				try:
					self.browser.send( "docs.create" , path="/test" , input=given )
					break
				except SystemExit as problem:
					# The answer to the last try was lost.
					if "id_taken" in str( problem ):
						break
					time.sleep( 0.3 )
			self.made += 1
			self.longest = max( self.longest , time.monotonic() - start )
			time.sleep( 0.02 )

	def all_there( self ):
		"""Whether every doc is there now, as someone else sees it."""
		made , cursor , seen = self.made , None , set()
		while True:
			given = { "collection": "cards" , "limit": 500 , **( { "cursor": cursor } if cursor else {} ) }
			page = self.browser.send( "docs.list" , path="/test" , input=given )
			seen |= { one[ "id" ] for one in page[ "items" ] }
			cursor = page.get( "next" )
			if not cursor:
				return made > 0 and all( f"saved-{n}" in seen for n in range( made ) )


def visit( path="/" ):
	"""What a visitor of the public site gets."""
	asked = urllib.request.Request( f"http://localhost:{SITES_PORT}{path}" , headers={ "Host": SITE } )
	with urllib.request.urlopen( asked , timeout=5 ) as answer:
		return answer.read().decode()


class Visitor:
	"""Someone who loads the public site all the time."""

	def __init__( self ):
		self.seen , self.problems , self.goes_on = 0 , [] , True
		self.thread = threading.Thread( target=self.look , daemon=True )
		self.thread.start()

	def look( self ):
		while self.goes_on:
			try:
				if visit() != "Hello":
					self.problems.append( "another text" )
			except OSError as problem:
				self.problems.append( str( problem ) )
			self.seen += 1
			time.sleep( 0.05 )


def publish( browser ):
	"""Has the app put a page on its public site, once the owner has let it."""
	one = browser.send( "sites.settings" )[ "items" ][ 0 ]
	of = { "app": one[ "app" ] , "name": one[ "name" ] }
	browser.send( "sites.allow" , input={ **of , "sum": one[ "sum" ] } )

	def ask( verb , given ):
		requests = [ { "verb": f"sites.{verb}" , "input": given } ]
		given = { "lambda": "lambdas/docs" , "input": { "requests": requests } }
		answer = browser.send( "lambdas.call" , path="/test" , input=given )[ "answers" ][ 0 ]
		if "result" not in answer:
			raise SystemExit( f"sites.{verb}: {answer}" )
		return answer[ "result" ]

	update = ask( "begin" , { "site": "blog" } )[ "update" ]
	ask( "put" , { "update": update , "items": [ { "path": "index.html" , "text": "Hello" } ] } )
	ask( "finish" , { "update": update } )


def site_server():
	"""Which one it is, and when it began."""
	return docker( "inspect" , "--format" , "{{.Id}} {{.State.StartedAt}}" , SITES )


def stamps():
	"""Which containers are up. The names of those that wait are in docker ps too."""
	return { name: docker( "inspect" , "--format" , "{{.Created}} {{.State.Running}} {{.HostConfig.RestartPolicy.Name}}" , name ) for name in ( NAME , f"{NAME}-runner" ) }


def left_behind():
	names = docker( "ps" , "--all" , "--format" , "{{.Names}}" , "--filter" , f"name={NAME}" ).split()
	return [ name for name in names if name.endswith( "-old" ) ]


def wait_until_healthy():
	for _ in range( 100 ):
		if docker( "inspect" , "--format" , "{{.State.Health.Status}}" , NAME ) == "healthy":
			break
		time.sleep( 0.2 )


def add_app( folder ):
	"""An app with a lambda, in a folder that the host can read."""
	repo = PROJECT / "tests/browser"
	words = [ "run" , "--rm" , "--user" , "0:0" , "--volume" , f"{folder}/data:/data" , "--volume" , f"{repo}:/from:ro" ]
	docker( *words , "alpine:3.24" , "sh" , "-c" , "cp -r /from/repo /data/test-repo && chown -R 10001:10001 /data/test-repo" )
	docker( "restart" , NAME )
	wait_until_healthy()
	must( folder , "docker/host.sh" , "releases" , "--wait" )
	must( folder , "docker/host.sh" , "add-app" , "-" , text=( repo / "app.yaml" ).read_text() + SITE_OF_APP )


def set_up( first ):
	"""Gives the browser of the owner, and the recovery key."""
	browser = sign_in( first )
	browser.send( "setup.finish" , input={ "name": "Sam" , "instance": "Home" } )
	return browser , browser.send( "test.recovery" )


def try_updates( first , browser ):
	"""Versions that are broken, a deploy that is killed, a good one, and the way back."""
	add_app( first )
	publish( browser )
	# Its server looks once a second.
	time.sleep( 3 )
	saver , visitor , server , good = Saver( browser ) , Visitor() , site_server() , []
	for what , ( file , line , more ) in BROKEN.items():
		path = first / file
		text = path.read_text()
		if text.count( line ) != 1:
			raise SystemExit( f"{file} has no line {line}" )
		before , started = stamps() , time.monotonic()
		path.write_text( text.replace( line , line + more ) )
		worked , said = run( first , "docker/run.sh" , "--build" )
		path.write_text( text )
		print( f"       {time.monotonic() - started:.0f} s for one that {what}" )
		right = not worked and stamps() == before and not left_behind() and saver.all_there()
		good.append( check( f"one that {what} makes room for the old one" , right or said[ -3000: ] , True ) )
	seen = json.dumps( browser.send( "attention.list" ) )
	good.append( check( "the owner sees it" , "update_failed" in seen or seen , True ) )

	# It is killed once the old host is out of the way.
	process = subprocess.Popen( [ "docker/run.sh" , "--build" ] , cwd=first , env=environment() , stdout=subprocess.DEVNULL , stderr=subprocess.DEVNULL )
	while process.poll() is None and not left_behind():
		time.sleep( 0.05 )
	process.kill()
	process.wait()
	good.append( check( "a deploy is killed" , bool( left_behind() ) , True ) )
	worked , said = run( first , "docker/run.sh" , "--build" )
	good.append( check( "the next one puts it right and goes on" , worked and not left_behind() or said[ -3000: ] , True ) )
	good.append( check( "nothing is lost" , saver.all_there() , True ) )
	good.append( check( "all limits are there" , run( first , "docker/check.sh" )[ 0 ] , True ) )
	seen = json.dumps( browser.send( "attention.list" ) )
	good.append( check( "the owner sees nothing any more" , "update_failed" in seen , False ) )

	saver.longest = 0
	worked , said = run( first , "docker/run.sh" , "--build" )
	good.append( check( "a good one" , worked or said[ -3000: ] , True ) )
	print( f"       nobody could save for {saver.longest:.1f} s" )
	now = stamps()
	worked , said = run( first , "docker/run.sh" , "previous" )
	good.append( check( "the one before comes back" , worked and stamps() != now or said[ -3000: ] , True ) )
	worked , said = run( first , "docker/run.sh" , "previous" )
	good.append( check( "and the newest again" , worked and stamps() == now or said[ -3000: ] , True ) )
	good.append( check( "nothing is lost" , saver.all_there() , True ) )
	saver.goes_on = False
	saver.thread.join( 30 )
	print( f"       {saver.made} docs were saved meanwhile" )
	docker( "stop" , NAME )
	time.sleep( 1 )
	visitor.goes_on = False
	visitor.thread.join( 30 )
	docker( "start" , NAME )
	wait_until_healthy()
	good.append( check( "the public site is up all the time, also without the host" , visitor.problems[ :5 ] , [] ) )
	good.append( check( "its server is still the same one" , site_server() == server and visitor.seen > 100 , True ) )
	print( f"       {visitor.seen} visits meanwhile" )
	return all( good )


def try_local( first , browser , recovery ):
	"""The records go back to what they were before the last update, without any saved keys. It gives
	a browser that knows nothing of before."""
	add = lambda name: browser.send( "docs.create" , path="/test" , input={ "collection": "cards" , "id": name , "data": { "n": 1 } } )
	add( "before" )
	worked , said = run( first , "docker/run.sh" , "--build" )
	good = [ check( "one more update" , worked or said[ -3000: ] , True ) ]
	add( "after" )
	for verb in ( "docs.delete" , "docs.purge" ):
		browser.send( verb , path="/test" , input={ "collection": "cards" , "id": "before" } )
	worked , said = run( first , "docker/restore.sh" , "local" )
	good.append( check( "the records go back" , worked or said[ -3000: ] , True ) )
	# A browser that knew more asks the person first, which tests/browser/restoring.spec.js has.
	good.append( check( "the browser is still signed in" , browser.send( "session.me" )[ "restored" ] is not None , True ) )
	other = sign_in( first )
	other.send( "test.recover" , input=recovery )
	there = set()
	for name in ( "before" , "after" ):
		try:
			other.send( "docs.get" , path="/test" , input={ "collection": "cards" , "id": name } )
			there.add( name )
		except SystemExit as problem:
			if "not_found" not in str( problem ):
				raise
	# What was deleted for good since then stays away.
	good.append( check( "what was made after it is gone, and what was purged does not come back" , there , set() ) )
	saved = other.send( "docs.get" , path="/test" , input={ "collection": "cards" , "id": "saved-0" } )
	good.append( check( "the rest is there" , saved[ "data" ] , { "n": 0 } ) )
	return all( good ) , other


def try_new_key( first , old , recovery ):
	"""Another secret.key, and everything is still there."""
	before = ( first / "config/secret.key" ).read_bytes()
	saver = Saver( old )
	time.sleep( 1 )
	saver.goes_on = False
	saver.thread.join( 30 )
	worked , said = run( first , "docker/host.sh" , "new-secret-key" )
	good = [ check( "the host gets another key" , worked or said[ -3000: ] , True ) ]
	good.append( check( "it is another one" , ( first / "config/secret.key" ).read_bytes() != before , True ) )
	good.append( check( "and the old one is kept" , len( list( ( first / "config" ).glob( "secret.key.until-*" ) ) ) , 1 ) )
	try:
		old.send( "attention.list" )
		is_out = False
	except SystemExit:
		is_out = True
	good.append( check( "everyone is signed out" , is_out , True ) )
	saver.browser = sign_in( first )
	saver.browser.send( "test.recover" , input=recovery )
	good.append( check( "nothing is lost" , saver.all_there() , True ) )
	good.append( check( "so is the public site" , visit() , "Hello" ) )
	good.append( check( "all limits are still there" , run( first , "docker/check.sh" )[ 0 ] , True ) )
	worked , said = run( first , "docker/run.sh" , "--build" )
	good.append( check( "a new version still works" , worked or said[ -3000: ] , True ) )
	return all( good )


def try_restore( first ):
	"""All of it is gone but the backups and the saved keys."""
	browser = sign_in( first )
	keys = must( first , "docker/host.sh" , "save-keys" )
	browser.send( "keys.confirm" , input={ "code": re.search( r"code: (.+)" , keys )[ 1 ] } )
	must( first , "docker/backup.sh" )
	remove_containers()

	second = checkout( "second" )
	drive = str( FOLDER / "drive" )
	worked , said = run( second , "docker/restore.sh" , drive , text="nothing\n" )
	good = [ check( "something else is no key" , worked or ( second / "config/config.yaml" ).exists() , False ) ]
	worked , said = run( second , "docker/restore.sh" , drive , text=keys )
	good.append( check( "the host is put back" , worked or said[ -3000: ] , True ) )
	if not worked:
		return False
	good.append( check( "it says to when" , "Everything is as it was at" in said , True ) )
	good.append( check( "no key is in what it says" , any( line in said for line in keys.split() if len( line ) > 30 ) , False ) )
	me = sign_in( second ).send( "session.me" )
	good.append( check( "it knows its owner" , me[ "name" ] , "Sam" ) )
	good.append( check( "and that it was restored" , me[ "restored" ] is not None , True ) )
	good.append( check( "the public site is back" , visit() , "Hello" ) )
	good.append( try_exports( second , drive , keys ) )
	return all( good )


def try_exports( second , drive , keys ):
	"""The app goes to a new host that has nothing, also from the backups alone."""
	( FOLDER / "phrase" ).write_text( "correct horse battery staple\n" )
	phrase = [ "--passphrase-file" , str( FOLDER / "phrase" ) ]
	export , part = FOLDER / "app.export" , FOLDER / "part.export"
	in_shell = [ "bash" , "-c" , 'to="$1"; shift; "$@" >"$to"' , "sh" , str( export ) ]
	worked , said = run( second , *in_shell , "docker/host.sh" , "export" , "test" , *phrase )
	good = [ check( "an app is exported" , worked and export.stat().st_size > 10_000 or said[ -3000: ] , True ) ]
	words = [ "docker/restore.sh" , drive , "--only" , "app:test" , "--to" , str( part ) , *phrase ]
	worked , said = run( second , *words , text=keys )
	good.append( check( "and from a backup" , worked and part.stat().st_size > 10_000 or said[ -3000: ] , True ) )

	bring = [ "bash" , "-c" , 'from="$1"; shift; "$@" <"$from"' , "sh" ]
	take = [ "docker/host.sh" , "import" , "-" , *phrase ]
	_ , said = run( second , *bring , str( export ) , *take )
	good.append( check( "nothing is taken unasked" , "Nothing was changed" in said or said[ -3000: ] , True ) )
	_ , said = run( second , *bring , str( part ) , *take , "--yes" )
	good.append( check( "it is here already" , "Took 0 docs" in said or said[ -3000: ] , True ) )

	remove_containers()
	third = checkout( "third" )
	( third / "config/config.yaml" ).write_text( SETTINGS[ :SETTINGS.index( "repos:" ) ] )
	must( third , "docker/run.sh" , "--build" )
	worked , said = run( third , *bring , str( export ) , *take , "--yes" )
	good.append( check( "a new host takes it" , worked and "The host is yours now" in said or said[ -3000: ] , True ) )
	good.append( check( "with its code" , run( third , "docker/host.sh" , "releases" )[ 0 ] , True ) )
	browser = sign_in( third )
	good.append( check( "and its owner" , browser.send( "session.me" )[ "name" ] , "Sam" ) )
	return all( good )


def try_program():
	"""The host as one file, which scripts/restore-test.sh puts on other machines."""
	words = [ "docker" , "build" , "--file" , "docker/Dockerfile" , "--target" , "program" ]
	must( PROJECT , *words , "--build-arg" , "FEATURES=" , "--output" , str( FOLDER / "program" ) , "." )
	worked , said = run( FOLDER , str( FOLDER / "program/host" ) , "restore" , "names" , str( FOLDER / "bin" ) )
	return check( "the program runs by itself" , ( worked , "keys" in said ) , ( False , True ) )


def main():
	clean_up()
	good = False
	try:
		( FOLDER / "bin" ).mkdir( parents=True )
		( FOLDER / "drive" ).mkdir()
		none = FOLDER / "bin/systemctl"
		none.write_text( "#!/bin/sh\nexit 1\n" )
		none.chmod( 0o755 )
		first = checkout( "first" )
		( first / "config/config.yaml" ).write_text( SETTINGS )
		must( first , "docker/run.sh" , "--build" )
		with ThreadPoolExecutor( 1 ) as pool:
			program = pool.submit( try_program )
			browser , recovery = set_up( first )
			good = try_updates( first , browser )
			is_back , browser = try_local( first , browser , recovery )
			good = is_back and good
			good = try_new_key( first , browser , recovery ) and good
			good = try_restore( first ) and good
			good = program.result() and good
	finally:
		if not good:
			subprocess.run( [ "docker" , "logs" , "--tail" , "40" , NAME ] , check=False )
		# The data belongs to the users of the containers.
		words = [ "run" , "--rm" , "--volume" , f"{FOLDER}:/all" , "alpine:3.24" , "rm" , "-rf" ]
		docker( *words , *( f"/all/{name}" for name in ( "first" , "second" , "third" , "drive" , "bin" , "program" , "phrase" , "app.export" , "part.export" ) ) )
		clean_up()
	raise SystemExit( 0 if good else 1 )


if __name__ == "__main__":
	main()
