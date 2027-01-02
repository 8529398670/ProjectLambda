"""Packs apps, runs them without any network, with virtual machines and with processes, and looks
for the same answers as on the host.

tests/sandbox.sh starts the runner and builds the images first. The containers and their data are
thrown away. The apps of another repo are packed too, if it is in target/more-apps.
"""

import json
import shutil
import subprocess
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from container import (
	APPS ,
	NAME ,
	RUNNER ,
	SCRATCH ,
	Browser ,
	check ,
	docker ,
	make_config ,
	run_host ,
)

TESTS = APPS.parent
MORE = SCRATCH / "more-apps"
ONE = f"{NAME}-one"
VOLUME = f"{NAME}-one"
NETWORK = f"{NAME}-alone"
RIGHTS = ( "SETUID" , "SETGID" , "SYS_CHROOT" , "MKNOD" , "CHOWN" )
MARKER = "Hidden-marker"
# Enough for a video and what the lambda beside it needs.
SANDBOXES = "sandboxes: {memory: 2600MB, cpu: 3, nested: {memory: 0MB}}\n"


def code_of( answer ):
	"""What is the same each time in an answer or an error."""
	if "error" in answer:
		return { name: answer[ "error" ].get( name ) for name in ( "code" , "source" ) }
	return answer[ "result" ]


class App:
	"""The app on one host."""

	def __init__( self , browser , slug ):
		self.browser , self.path = browser , f"/{slug}"

	def send( self , verb , given , answer_of="result" ):
		return self.browser.send( verb , answer_of , path=self.path , input=given )

	def call( self , name , answer_of="result" , **given ):
		given = { "lambda": f"lambdas/{name}" , "input": given }
		return self.browser.send( "lambdas.call" , answer_of , path=self.path , input=given )


def of_test( app ):
	"""What the lambdas of the other tests do: answers, errors, docs and files."""
	data = { "title": "milk" , "n": 1 }
	app.send( "docs.create" , { "collection": "cards" , "id": "milk" , "data": data } )
	change = { "collection": "cards" , "id": "milk" , "fields": { "n": 2 } }
	docs = { "collection": "cards" , "ids": [ "milk" ] , "change": True }
	requests = [ { "verb": "docs.get" , "input": { "collection": "cards" , "id": "milk" } } ]
	requests += [ { "verb": "docs.set" , "input": change } ]
	given = { "lambda": "lambdas/docs" , "input": { "requests": requests } , "docs": [ docs ] }
	read , changed = app.send( "lambdas.call" , given )[ "answers" ]
	# The same in WebAssembly and in JavaScript, each with a change that says what it was.
	others = {}
	for name in ( "docs-wasm" , "docs-js" ):
		given = { "lambda": f"lambdas/{name}" , "input": { "requests": requests } , "docs": [ docs ] }
		others[ name ] = [ one[ "status" ] for one in app.send( "lambdas.call" , given )[ "answers" ] ]
	put = { "collection": "cards" , "doc": "milk" , "name": "a.txt" , "type": "text/plain" }
	steps = [ { "put": put , "text": "A line of text.\n" , "times": 50_000 } ]
	given = { "lambda": "lambdas/files" , "input": { "steps": steps } , "docs": [ docs ] }
	file = app.send( "lambdas.call" , given )[ "answers" ][ 0 ][ "result" ][ "id" ]
	given[ "input" ] = { "steps": [ { "get": file } , { "get": file , "range": "bytes=16-31" } ] }
	got = app.send( "lambdas.call" , given )[ "answers" ]
	for one in got:
		one[ "about" ] = { name: one[ "about" ][ name ] for name in ( "name" , "type" ) }
	errors = {
		"exit": app.call( "play" , "error" , exit=3 ) ,
		"signal": app.call( "play" , "error" , signal=9 ) ,
		"no JSON": app.call( "play" , "error" , stdout="hello" ) ,
		"too long": app.call( "sleeper" , "error" ) ,
	}
	return {
		"echo": app.call( "echo" , a=1 )[ "input" ] ,
		"around": app.call( "echo" )[ "around" ] ,
		"read": read[ "result" ][ "data" ] ,
		"changed": changed[ "result" ][ "revision" ] ,
		"others": check( "WebAssembly and JavaScript" , others , { name: [ 200 , 200 ] for name in others } ) ,
		"files": got ,
		"errors": { name: code_of( { "error": error } ) for name , error in errors.items() } ,
		"left": app.call( "play" , stdout='{"result": 1}' , leave=1000 ) ,
	}


def of_packed( app ):
	return { "image": app.call( "image" , numbers=[ 1 , 2 , 3 ] ) }


def of_todo( app ):
	for number , title in enumerate( [ "pears" , "apples" , "milk" ] ):
		data = { "title": title , "list": "todo" , "order": number }
		app.send( "docs.create" , { "collection": "cards" , "id": f"todo-{title}" , "data": data } )
	docs = [ { "collection": "cards" , "change": True } ]
	given = { "lambda": "lambdas/sort-list" , "input": { "list": "todo" , "by": "title" } , "docs": docs }
	moved = app.send( "lambdas.call" , given )
	cards = app.send( "docs.list" , { "collection": "cards" } )[ "items" ]
	# On the host another app has docs in the same collection.
	cards = [ card for card in cards if card[ "data" ].get( "list" ) == "todo" ]
	order = sorted( cards , key=lambda card: card[ "data" ][ "order" ] )
	return { "moved": moved , "order": [ card[ "id" ] for card in order ] }


def of_slides( app ):
	"""One lambda makes a video for this and finds the slides in it, and the other one makes files of
	pictures, and says what is in the PDF."""
	found = {}
	for name in ( "find-slides" , "export-slides" ):
		job = app.send( "lambdas.start" , { "lambda": f"lambdas/{name}" , "input": {} } , "job" )
		for _ in range( 200 ):
			state = app.send( "lambdas.status" , { "id": job } )
			if state[ "state" ] not in ( "waiting" , "running" ):
				break
			time.sleep( 0.5 )
		found[ name ] = { "state": state[ "state" ] , "result": app.send( "lambdas.result" , { "id": job } ) }
	return found


# The apps, by their slugs: where each is, and what is asked there.
KNOWN = { "test": ( "/tests/browser/app.yaml" , of_test ) , "packed": ( "/tests/apps/packed/app.yaml" , of_packed ) }
REAL = { "todo": ( "/more/setup/todo.yaml" , of_todo ) , "slides": ( "/more/setup/slides.yaml" , of_slides ) }


def pack( folder , slug , *options ):
	"""Packs an app as docker/pack.sh does, from the containers of this test."""
	scripts = folder / "checkout" / "docker"
	if not scripts.exists():
		# With --portal it compiles the host from there.
		leave = shutil.ignore_patterns( "target" , ".git" , "node_modules" , "data" , "secret.key" , "config.yaml.bak" )
		shutil.copytree( TESTS.parent , scripts.parent , ignore=leave )
		names = scripts / "lib.sh"
		text = names.read_text().replace( "\ncontainer=projectlambda\n" , f"\ncontainer={NAME}\n" )
		text = text.replace( "\nrunner=projectlambda-runner\n" , f"\nrunner={RUNNER}\n" )
		names.write_text( text )
	started = time.monotonic()
	with open( folder / f"{slug}.tar" , "wb" ) as file:
		done = subprocess.run( [ scripts / "pack.sh" , slug , *options ] , check=False , stdout=file , stderr=subprocess.PIPE )
	if done.returncode != 0:
		raise SystemExit( done.stderr.decode()[ -3000: ] )
	size = ( folder / f"{slug}.tar" ).stat().st_size / 1e6
	print( f"       {slug} is packed: {size:.0f} MB in {time.monotonic() - started:.0f} s" )
	# The other machine has only the file.
	docker( "image" , "rm" , f"{NAME}-{slug}" )


class Packed:
	"""A container with one app, as README.md says to run it, but without any network."""

	def __init__( self , folder , slug , kind ):
		self.slug , self.kind , self.image = slug , kind , f"{NAME}-{slug}"
		self.config = folder / f"{slug}-{kind}.yaml"
		text = docker( "run" , "--rm" , "--network" , "none" , self.image , "example-config" )
		if kind == "processes":
			text = text.replace( "runner: firecracker" , "runner: processes  " )
		text = text.replace( "memory: 4GB" , "memory: 2600MB" ).replace( "nested: {memory: 1GB}" , "nested: {memory: 0MB}" )
		text = text.replace( "cpu: 2 " , "cpu: 3 " )
		if slug == "packed":
			# Those that wait for the next call would look like something that is left.
			text = text.replace( "\nsandboxes:\n" , "\nsandboxes:\n  ready: {for: 1s, longest: 1s}\n" )
		text = text.replace( "# secrets:" , "secrets:" ).replace( "\n#   " , "\n  " )
		self.config.write_text( text.replace( 'value: ""' , 'value: "a-value-for-tests"' ) + "\n" )
		self.config.chmod( 0o600 )
		docker( "volume" , "create" , VOLUME )
		self.start()

	def start( self ):
		words = [ "run" , "--detach" , "--name" , ONE , "--network" , NETWORK , "--stop-timeout" , "45" ]
		words += [ "--volume" , f"{self.config}:/app/config/config.yaml" , "--volume" , f"{VOLUME}:/app/data" ]
		words += [ "--cap-drop" , "ALL" , *( word for right in RIGHTS for word in ( "--cap-add" , right ) ) ]
		if self.kind == "machines":
			words += [ "--device" , "/dev/kvm" ]
		docker( *words , self.image )
		for _ in range( 200 ):
			state = docker( "inspect" , "-f" , "{{.State.Status}} {{.State.Health.Status}}" , ONE )
			if state == "running healthy":
				break
			if not state.startswith( "running" ):
				raise SystemExit( f"the packed {self.slug} did not start: {log()}" )
			time.sleep( 0.3 )
		else:
			raise SystemExit( f"the packed {self.slug} is not healthy: {log()}" )
		place = docker( "inspect" , "-f" , "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}" , ONE )
		link = docker( "exec" , ONE , "host" , "owner-link" ).split()[ -1 ]
		self.browser = Browser( link , "http://localhost:7363" , f"http://{place}:7363" )
		self.app = App( self.browser , self.slug )

	def stop( self ):
		started = time.monotonic()
		docker( "stop" , ONE )
		code = docker( "inspect" , "-f" , "{{.State.ExitCode}}" , ONE )
		good = check( "it stops by itself" , ( code , time.monotonic() - started < 20 ) , ( "0" , True ) )
		docker( "rm" , ONE )
		return good

	def drop( self ):
		subprocess.run( [ "docker" , "rm" , "--force" , ONE ] , check=False , capture_output=True )
		subprocess.run( [ "docker" , "volume" , "rm" , VOLUME ] , check=False , capture_output=True )


def log():
	done = subprocess.run( [ "docker" , "logs" , "--tail" , "60" , ONE ] , check=False , capture_output=True )
	return ( done.stdout + done.stderr ).decode()


def as_root( *words ):
	"""Runs something in the container as root, which still cannot look into what others have."""
	return docker( "exec" , "--user" , "0:0" , ONE , *words )


def users():
	"""The users of all processes there."""
	lines = docker( "top" , ONE , "-eo" , "uid,pid" ).splitlines()[ 1: ]
	return [ int( line.split()[ 0 ] ) for line in lines ]


def shared():
	"""The shared memory, semaphores and message queues there."""
	script = "tail -q -n +2 /proc/sysvipc/shm /proc/sysvipc/sem /proc/sysvipc/msg; ls /dev/mqueue"
	return as_root( "sh" , "-c" , script )


def nothing_left( what ):
	"""No process of a lambda or a guard, no tree of files, and nothing in memory."""
	for _ in range( 100 ):
		left = [ user for user in users() if user >= 20_000 ] , as_root( "ls" , "/app/data/roots/run" ) , shared()
		if left == ( [] , "" , "" ):
			break
		time.sleep( 0.1 )
	return check( f"nothing is left after {what}" , left , ( [] , "" , "" ) )


def image_sum():
	"""What all systems and all code there are now, with modes and users."""
	script = "cd /app/data/roots && find . -path ./run -prune -o -exec stat -c '%n %a %u %s' {} + | sort | sha256sum"
	files = "cd /app/data/roots && find . -path ./run -prune -o -type f -perm -o=r -exec sha256sum {} + | sort | sha256sum"
	return as_root( "sh" , "-c" , script ) , as_root( "sh" , "-c" , files )


def try_to_get_out( app ):
	"""What a lambda can do that has no virtual machine around it."""
	good = [ nothing_left( "the usual calls" ) ]
	before = image_sum()
	with ThreadPoolExecutor( 1 ) as pool:
		waiting = pool.submit( app.call , "pry" , do="wait" , seconds=8 , marker=MARKER )
		time.sleep( 2 )
		seen = app.call( "pry" , do="look" )
		good.append( check( "the other one still runs" , waiting.done() , False ) )
		other = waiting.result()
	worked = { name: how for name , how in seen[ "tried" ].items() if not how.startswith( "refused" ) }
	good += [
		check( f"{len( seen[ 'tried' ] )} ways out" , worked , {} ) ,
		check( "processes that it could end" , seen[ "others" ] , [] ) ,
		check( "a user of its own" , seen[ "user" ] >= 20_000 and seen[ "user" ] != other , True ) ,
		check( "no groups, and nothing open" , ( seen[ "groups" ] , seen[ "files" ] ) , ( [] , [] ) ) ,
		check( "it can never gain rights" , ( seen[ "rights" ] , seen[ "has_proc" ] ) , ( 1 , False ) ) ,
		check( "no folder of the app" , "app" in seen[ "top" ] , False ) ,
		nothing_left( "looking around" ) ,
	]
	good.append( check( "it leaves processes" , app.call( "pry" , do="leave" ) , "left" ) )
	good.append( nothing_left( "that" ) )
	good.append( check( "it starts as many as it can" , app.call( "pry" , do="fork" ) , True ) )
	good.append( nothing_left( "that" ) )
	good.append( check( "it shares memory" , app.call( "pry" , do="share" ) , [ True ] * 4 ) )
	good.append( nothing_left( "that" ) )
	for folder in ( "/tmp" , "/dev/shm" , "/scratch" ):
		error = app.call( "pry" , "error" , do="fill" , folder=folder )
		good.append( check( f"it fills {folder}" , error[ "source" ] , "lambda" ) )
		good.append( nothing_left( "that" ) )
	good.append( check( "it locks its folders" , app.call( "pry" , do="lock" , marker=MARKER ) , "locked" ) )
	good.append( nothing_left( "that" ) )
	good.append( check( "the next one finds nothing" , app.call( "pry" , do="clean" ) , [ [] , [] , [] ] ) )
	good.append( check( "all systems are as before" , image_sum() , before ) )
	good.append( nothing_left( "all of it" ) )
	return all( good )


def try_one( folder , slug , kind , wanted ):
	"""One app without any network, and the same again after a newer file took its place."""
	print( f"{slug}, packed, with {kind}" )
	ask = ( KNOWN | REAL )[ slug ][ 1 ]
	docker( "load" , "--input" , str( folder / f"{slug}.tar" ) )
	one = Packed( folder , slug , kind )
	good = False
	try:
		one.browser.send( "setup.finish" , input={ "name": "Sam" , "instance": "Home" } )
		found = ask( one.app )
		good = check( "the same answers as on the host" , found if found != wanted else True , True )
		if slug == "packed":
			seen = one.app.call( "pry" , do="look" )[ "tried" ]
			good = check( "no way out" , [ how for how in seen.values() if how.startswith( "worked" ) and kind != "machines" ] , [] ) and good
			if kind == "processes":
				good = try_to_get_out( one.app ) and good
		if slug == "test":
			recovery = one.browser.send( "test.recovery" )
			good = one.stop() and good
			one.start()
			one.browser.send( "test.recover" , input=recovery )
			listed = one.app.send( "docs.list" , { "collection": "cards" } )[ "items" ]
			good = check( "its docs after a new container" , [ doc[ "id" ] for doc in listed ] , [ "milk" ] ) and good
			good = check( "and a lambda" , one.app.call( "echo" , a=2 )[ "input" ] , { "a": 2 } ) and good
		return one.stop() and good
	finally:
		if not good:
			print( log() )
		one.drop()
		subprocess.run( [ "docker" , "image" , "rm" , one.image ] , check=False , capture_output=True )


def ask_portal( path , key="" , post=False ):
	"""Asks the packed host what a portal asks, from inside, and gives the status and the answer."""
	words = [ "curl" , "--silent" , "--write-out" , "\n%{http_code}" , "--header" , f"Authorization: Bearer {key}" ]
	words += [ "--request" , "POST" ] if post else []
	body , status = docker( "exec" , ONE , *words , f"http://localhost:7363{path}" ).rsplit( "\n" , 1 )
	return int( status ) , json.loads( body ) if body.startswith( "{" ) else body


def words_of_portal():
	"""What is in the program of a packed host about the portal."""
	program = subprocess.run( [ "docker" , "exec" , "--user" , "0:0" , ONE , "cat" , "/app/host" ] , check=True , capture_output=True ).stdout
	words = ( b"ProjectPortal" , b"owner-login-link" , b"portal-connect" , b"key_rotation" , b"portal.js" )
	return [ word.decode() for word in words if word in program ]


def with_portal( folder , slug ):
	"""The same app once without the portal and once with it."""
	print( f"{slug}, packed, without --portal and with it" )
	docker( "load" , "--input" , str( folder / f"{slug}.tar" ) )
	one = Packed( folder , slug , "processes" )
	good = False
	try:
		good = check( "no address of it" , [ ask_portal( path )[ 0 ] for path in ( "/api/me" , "/login/" , "/" ) ] , [ 404 , 404 , 200 ] )
		good = check( "no word of it" , words_of_portal() , [] ) and good
	finally:
		one.drop()
		subprocess.run( [ "docker" , "image" , "rm" , one.image ] , check=False , capture_output=True )
	docker( "load" , "--input" , str( folder / "portal" / f"{slug}.tar" ) )
	one = Packed( folder , slug , "processes" )
	try:
		one.browser.send( "setup.finish" , input={ "name": "Sam" , "instance": "Home" } )
		good = check( "its words" , len( words_of_portal() ) , 5 ) and good
		key = docker( "exec" , ONE , "host" , "portal-connect" , "--days" , "30" , "--sign-me-in" ).split()[ 0 ]
		status , me = ask_portal( "/api/me" , key )
		good = check( "who it is" , ( status , me[ "contract" ] , me[ "kind" ] ) , ( 200 , 4 , "service" ) ) and good
		status , made = ask_portal( "/api/portal/owner-login-link" , key , post=True )
		good = check( "a link" , ( status , made[ "login_path" ][ :8 ] ) , ( 200 , "/login/#" ) ) and good
		status , new = ask_portal( "/api/keys/self/rotate" , key , post=True )
		again = [ ask_portal( "/api/me" , one )[ 0 ] for one in ( key , new[ "credential" ] ) ]
		return check( "another secret" , ( status , again ) , ( 200 , [ 401 , 200 ] ) ) and good
	finally:
		if not good:
			print( log() )
		one.drop()
		subprocess.run( [ "docker" , "image" , "rm" , one.image ] , check=False , capture_output=True )


def on_host( folder , apps ):
	"""The answers of the host itself, which also packs all of them."""
	repos = "repos: {test: {folder: /tests/browser/repo}, packed: {folder: /tests/apps/packed}"
	repos += ", apps: {folder: /more}}\n" if MORE.exists() else "}\n"
	config = folder / "config"
	config.mkdir()
	make_config( config , repos + SANDBOXES )
	run_host( config , TESTS , *( [ "--volume" , f"{MORE}:/more:ro" ] if MORE.exists() else [] ) )
	browser = Browser( docker( "exec" , NAME , "/app/host" , "owner-link" ).split()[ -1 ] )
	browser.send( "setup.finish" , input={ "name": "Sam" , "instance": "Home" } )
	# Not all of them are fine, and those are in no app here.
	words = [ "docker" , "exec" , NAME , "/app/host" , "releases" , "--wait" ]
	subprocess.run( words , check=False , capture_output=True )
	answers = {}
	for slug , ( file , ask ) in apps.items():
		docker( "exec" , NAME , "/app/host" , "add-app" , file )
		answers[ slug ] = json.loads( json.dumps( ask( App( browser , slug ) ) ) )
		print( f"       {slug} on the host: {json.dumps( answers[ slug ] )[ :300 ]}" )
		pack( folder , slug )
	( folder / "portal" ).mkdir()
	( folder / "test.tar" ).rename( folder / "plain.tar" )
	pack( folder , "test" , "--portal" )
	( folder / "test.tar" ).rename( folder / "portal" / "test.tar" )
	( folder / "plain.tar" ).rename( folder / "test.tar" )
	return answers


def main():
	good = False
	SCRATCH.mkdir( exist_ok=True )
	docker( "network" , "create" , "--internal" , NETWORK )
	apps = KNOWN | ( REAL if MORE.exists() else {} )
	try:
		with tempfile.TemporaryDirectory( dir=SCRATCH ) as place:
			folder = Path( place )
			try:
				answers = on_host( folder , apps )
				good = True
			finally:
				if not good:
					subprocess.run( [ "docker" , "logs" , "--tail" , "40" , NAME ] , check=False )
				subprocess.run( [ "docker" , "rm" , "--force" , NAME ] , check=False , capture_output=True )
			# The runner beside it is not needed any more, and neither is what they had.
			docker( "stop" , RUNNER )
			for slug , wanted in answers.items():
				for kind in ( "machines" , "processes" ):
					good = try_one( folder , slug , kind , wanted ) and good
			good = with_portal( folder , "test" ) and good
	finally:
		subprocess.run( [ "docker" , "network" , "rm" , NETWORK ] , check=False , capture_output=True )
	raise SystemExit( 0 if good else 1 )


if __name__ == "__main__":
	main()
