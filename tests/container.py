"""Runs lambdas with both containers, and with the limits that docker/run.sh sets.

tests/sandbox.sh starts the runner and builds the image first. The container and its data are
thrown away.
"""

import json
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.request
from concurrent.futures import Future , ThreadPoolExecutor
from pathlib import Path

RUNNER , DATA = sys.argv[ 1: ]
IMAGE = f"{RUNNER}:host"
NAME = f"{RUNNER}-real"
PORT = 7399
ADDRESS = f"http://localhost:{PORT}"
APPS = Path( __file__ ).resolve().parent / "browser"
# Docker on macOS sees the project, but not the usual place for temporary files.
SCRATCH = APPS.parent.parent / "target"
TIMEOUTS = 200
MARKER = "Hidden-marker"


def docker( *words ):
	done = subprocess.run( [ "docker" , *words ] , check=True , capture_output=True , text=True )
	return done.stdout.strip()


class Browser:
	"""Someone who is signed in. What it sends is sealed by the shell's own files."""

	def __init__( self , link , *where ):
		"""`where` is the address of another host, and the place where it really is."""
		words = [ "node" , str( APPS / "ask.js" ) , *( where or [ ADDRESS ] )[ :1 ] , link , *where[ 1: ] ]
		pipe = subprocess.PIPE
		self.process = subprocess.Popen( words , stdin=pipe , stdout=pipe , text=True , bufsize=1 )
		self.lock = threading.Lock()
		self.waiting = {}
		threading.Thread( target=self.read , daemon=True ).start()

	def read( self ):
		for line in self.process.stdout:
			answer = json.loads( line )
			self.waiting.pop( answer[ "number" ] ).set_result( answer[ "envelope" ] )
		for waiting in list( self.waiting.values() ):
			waiting.set_exception( RuntimeError( "the browser has ended" ) )

	def send( self , verb , answer_of="result" , **request ):
		answer = Future()
		with self.lock:
			number = self.sent = getattr( self , "sent" , 0 ) + 1
			self.waiting[ number ] = answer
			line = { "number": number , "request": { "verb": verb , **request } }
			self.process.stdin.write( json.dumps( line ) + "\n" )
		envelope = answer.result( timeout=110 )
		if answer_of not in envelope:
			raise SystemExit( f"{verb}: {envelope}" )
		return envelope[ answer_of ]


def make_config( folder , more ):
	"""Writes the settings, and the key if there is none yet."""
	# The container's user has a number of its own, and has to read these.
	folder.chmod( 0o755 )
	mount = f"{folder}:/app/config"
	docker( "run" , "--rm" , "--user" , "0:0" , "-v" , mount , IMAGE , "config" , "init" )
	settings = f"address: {ADDRESS}\nlisten: {{port: {PORT}}}\n"
	# On Linux this one belongs to root.
	( folder / "config.yaml" ).unlink()
	( folder / "config.yaml" ).write_text( settings + more )
	script = "chmod 644 /app/config/*"
	docker( "run" , "--rm" , "--user" , "0:0" , "-v" , mount , "--entrypoint" , "sh" , IMAGE , "-c" , script )


def run_host( folder , apps , *more ):
	"""Starts the host, which sees the folder with the repos as /tests. `more` is for Docker."""
	docker(
		"run" , "--detach" , "--name" , NAME , "--init" , "--stop-timeout" , "45" ,
		"--publish" , f"127.0.0.1:{PORT}:{PORT}" ,
		"--volume" , f"{folder}:/app/config:ro" , "--volume" , f"{apps}:/tests:ro" ,
		"--volume" , f"{DATA}:/app/data" ,
		"--read-only" , "--tmpfs" , "/tmp:rw,noexec,nosuid,nodev,size=64m" ,
		"--cap-drop" , "ALL" , "--security-opt" , "no-new-privileges:true" ,
		"--memory" , "1g" , "--memory-swap" , "1g" , "--cpus" , "1" , "--pids-limit" , "4096" ,
		"--ulimit" , "core=0" , *more ,
		IMAGE ,
	)  # fmt: skip
	for _ in range( 100 ):
		try:
			urllib.request.urlopen( f"{ADDRESS}/_host/health" ).close()
			return
		except OSError:
			time.sleep( 0.1 )
	raise SystemExit( "the host did not start" )


def set_up():
	browser = Browser( docker( "exec" , NAME , "/app/host" , "owner-link" ).split()[ -1 ] )
	browser.send( "setup.finish" , input={ "name": "Sam" , "instance": "Home" } )
	docker( "exec" , NAME , "/app/host" , "releases" , "--wait" )
	docker( "exec" , NAME , "/app/host" , "add-app" , "/tests/app.yaml" )
	return browser


def machines():
	"""How many virtual machines there are."""
	lines = docker( "top" , RUNNER , "-eo" , "pid,args" ).splitlines()
	return sum( "firecracker" in line for line in lines )


AS_ROOT = [ "run" , "--rm" , "--network" , "none" , "--user" , "0:0" , "--volume" , f"{DATA}:/data:ro" ]


def scratch_disks():
	return docker( *AS_ROOT , "--entrypoint" , "ls" , IMAGE , "/data/vm/scratch" ).split()


def files_with( marker , control ):
	"""Which files of the data folder have it. The control comes last, so it shows that all
	of them were read."""
	words = [ "docker" , *AS_ROOT , "--volume" , f"{control}:/control:ro" , "--entrypoint" , "tar" ]
	words += [ IMAGE , "-cf" , "-" , "/data" , "/control" ]
	found = []
	quiet = subprocess.DEVNULL
	with subprocess.Popen( words , stdout=subprocess.PIPE , stderr=quiet ) as packing:
		with tarfile.open( fileobj=packing.stdout , mode="r|" ) as files:
			for file in files:
				if file.isfile() and marker in files.extractfile( file ).read():
					found.append( file.name )
	return found


def check( what , found , wanted ):
	print( f"{'ok    ' if found == wanted else 'WRONG '} {what}: {found}" )
	return found == wanted


def try_keys( browser ):
	"""A lambda that opens and changes docs with the keys that came with its call."""
	for name in ( "milk" , "bread" ):
		given = { "collection": "cards" , "id": name , "data": { "title": name , "n": 1 } }
		browser.send( "docs.create" , path="/test" , input=given )
	set_n = { "verb": "docs.set" , "input": { "collection": "cards" , "id": "milk" , "fields": { "n": 2 } } }
	requests = [ { "verb": "docs.list" , "input": { "collection": "cards" } } , set_n ]
	docs = [ { "collection": "cards" , "ids": [ "milk" , "bread" ] , "change": True } ]
	given = { "lambda": "lambdas/docs" , "input": { "requests": requests } , "docs": docs }
	listed , changed = browser.send( "lambdas.call" , path="/test" , input=given )[ "answers" ]
	titles = sorted( one[ "data" ][ "title" ] for one in listed[ "result" ][ "items" ] )
	return all( [
		check( "a lambda opens docs" , titles , [ "bread" , "milk" ] ) ,
		check( "and changes one" , changed[ "result" ][ "revision" ] , 2 ) ,
	])


def try_scratch( browser , folder ):
	"""What a call with keys writes to its disk is nowhere on the machine as it is."""
	data = { "title": MARKER }
	browser.send( "docs.create" , path="/test" , input={ "collection": "cards" , "data": data } )
	docs = [ { "collection": "cards" , "change": True } ]
	given = { "note": MARKER , "seconds": 20 }
	given = { "lambda": "lambdas/scratch" , "input": given , "docs": docs }
	( folder / "control" ).write_text( MARKER )
	with ThreadPoolExecutor( 1 ) as pool:
		call = pool.submit( browser.send , "lambdas.call" , path="/test" , input=given )
		time.sleep( 3 )
		disks = scratch_disks()
		found = files_with( MARKER.encode() , folder / "control" )
		good = [
			check( "the call still runs" , call.done() , False ) ,
			check( "it has a scratch disk" , len( disks ) > 0 , True ) ,
			check( "its text is in no file" , found , [ "control" ] ) ,
			check( "it read what it wrote" , call.result() , { "size": 1000 * len( MARKER ) } ) ,
		]
	for name in ( NAME , RUNNER ):
		log = subprocess.run( [ "docker" , "logs" , name ] , check=True , capture_output=True )
		good.append( check( f"nor in the log of {name}" , MARKER.encode() in log.stdout + log.stderr , False ) )
	return all( good )


def try_outside( browser ):
	"""Real sites, over the real network. The names of sslip.io have the address that is in them."""
	def ask( addresses , **more ):
		given = { "lambda": "lambdas/out" , "input": { "addresses": addresses } , **more }
		return browser.send( "lambdas.call" , path="/test" , input=given )

	secure , plain , other = ask( [ "https://example.com/" , "http://example.com/" , "https://example.org/" ] )
	good = [
		check( "a site with TLS" , secure[ 0 ] , 200 ) ,
		check( "a site without" , plain[ 0 ] , 200 ) ,
		check( "a site that is not allowed" , "example.org is not in allowed_hosts" in other[ 1 ] , True ) ,
	]
	# This machine, in every network it is in, with the router of each, and Docker's own.
	own = subprocess.run( [ "hostname" , "-I" ] , check=True , capture_output=True , text=True ).stdout.split()
	own = { address for address in own if "." in address }
	routers = { address.rsplit( "." , 1 )[ 0 ] + ".1" for address in own }
	private = sorted( own | routers | { "127.0.0.1" , "169.254.169.254" } )[ :20 ]
	answers = ask( [ f"http://{address.replace( '.' , '-' )}.sslip.io/" for address in [ "1.1.1.1" , *private ] ] )
	good.append( check( "a public address" , "site_not_allowed" in answers[ 0 ][ 1 ] or answers[ 0 ][ 0 ] == 502 , False ) )
	# Some routers do not pass on names with a private address, and then they are not found.
	refused = [ "has a private address" in why or "was not found" in why for _ , why in answers[ 1: ] ]
	good.append( check( f"{len( private )} addresses of this network" , all( refused ) , True ) )
	looked_up = sum( "has a private address" in why for _ , why in answers[ 1: ] )
	good.append( check( "some of them had an address" , looked_up > 0 , True ) )

	# The name of a site can say what is in a doc, so a call with keys leaves none in the log.
	docs = [ { "collection": "cards" , "change": True } ]
	ask( [ "https://marker-of-a-doc.example.org/" ] , docs=docs )
	log = subprocess.run( [ "docker" , "logs" , NAME ] , check=True , capture_output=True ).stderr.decode()
	good.append( check( "the log names a site" , "example.org is not in allowed_hosts" in log , True ) )
	good.append( check( "but none of a call with keys" , "marker-of-a-doc" in log , False ) )
	return all( good )


def try_everywhere( browser ):
	"""A lambda that reaches every public site, and no place that belongs to this one."""
	def ask( *steps ):
		given = { "lambda": "lambdas/fetcher" , "input": { "steps": steps } }
		return browser.send( "lambdas.call" , path="/test" , input=given )[ "answers" ]

	def there( address ):
		return { "site": f"http://{address.replace( '.' , '-' )}.sslip.io/" }

	good = [
		check( "any site" , ask( { "site": "https://www.iana.org/" } )[ 0 ][ 0 ] , 200 ) ,
		check( "another port" , ask( { "site": "http://example.org:8080/" } )[ 0 ][ 0 ] , 403 ) ,
		check( "20 connections and no more" , ask( { "open": 22 } )[ 0 ] , [ 200 ] * 20 + [ 503 ] * 2 ) ,
	]
	own = subprocess.run( [ "hostname" , "-I" ] , check=True , capture_output=True , text=True ).stdout.split()
	own = [ address for address in own if "." in address ][ :10 ]
	with urllib.request.urlopen( "https://one.one.one.one/cdn-cgi/trace" ) as answer:
		lines = answer.read().decode().splitlines()
	outer = next( line.removeprefix( "ip=" ) for line in lines if line.startswith( "ip=" ) )
	answers = ask( *( there( address ) for address in [ *own , "127.0.0.1" , "169.254.169.254" ] ) )
	good.append( check( "a place in this network" , [ one for one in answers if one[ 0 ] == 200 ] , [] ) )
	if "." in outer:
		said = ask( there( outer ) )[ 0 ][ 1 ]
		good.append( check( "the address of this network" , "where the host is" in said , True ) )
	return all( good )


def try_repos():
	"""Gets real repos, which needs Git and the certificates in the image."""
	def add( address ):
		words = [ "docker" , "exec" , NAME , "/app/host" , "add-repo" , "more" , address ]
		return subprocess.run( words , check=False , capture_output=True , text=True ).stderr

	empty = add( "https://github.com/octocat/Hello-World" )
	none = add( "https://github.com/octocat/there-is-no-such-repo" )
	return all( [
		check( "a repo without pages" , "no pages and no lambdas" in empty or empty , True ) ,
		check( "a repo that is not there" , "it is private or is not there" in none or none , True ) ,
	])


def try_lambdas( browser ):
	def call( name , answer_of="result" , **given ):
		given = { "lambda": f"lambdas/{name}" , "input": given }
		return browser.send( "lambdas.call" , answer_of , path="/test" , input=given )

	listed = { "verb": "docs.list" , "input": { "collection": "notes" } }
	good = [
		check( "a lambda" , call( "echo" , a=1 )[ "input" ] , { "a": 1 } ) ,
		check( "its request" , call( "docs" , requests=[ listed ] )[ "answers" ][ 0 ][ "status" ] , 200 ) ,
	]
	# Eight run at once, and the others wait for them.
	with ThreadPoolExecutor( 12 ) as pool:
		errors = pool.map( lambda _: call( "sleeper" , "error" ) , range( TIMEOUTS ) )
		ends = { ( error[ "code" ] , error[ "source" ] ) for error in errors }
	good += [
		check( f"{TIMEOUTS} timeouts" , ends , { ( "timed_out" , "lambda" ) } ) ,
		check( "no more machines than fit" , machines() <= 8 , True ) ,
		check( "a lambda after that" , call( "echo" , a=2 )[ "input" ] , { "a": 2 } ) ,
	]
	with ThreadPoolExecutor( 1 ) as pool:
		last = pool.submit( call , "sleeper" , "error" )
		time.sleep( 0.3 )
		docker( "stop" , NAME )
		good.append( check( "a lambda during a stop" , last.result()[ "source" ] , "lambda" ) )
	time.sleep( 1 )
	good.append( check( "machines after the stop" , machines() , 0 ) )
	good.append( check( "scratch disks after the stop" , scratch_disks() , [] ) )
	good.append( check( "exit code" , docker( "inspect" , "-f" , "{{.State.ExitCode}}" , NAME ) , "0" ) )
	return all( good )


def main():
	good = False
	SCRATCH.mkdir( exist_ok=True )
	with tempfile.TemporaryDirectory( dir=SCRATCH ) as folder:
		try:
			settings = "sandboxes: {memory: 2GB, cpu: 2}\n"
			settings += "repos: {test: {folder: /tests/repo}}\n"
			make_config( Path( folder ) , settings )
			run_host( Path( folder ) , APPS )
			browser = set_up()
			good = try_keys( browser ) and try_scratch( browser , Path( folder ) )
			good = try_outside( browser ) and good
			good = try_everywhere( browser ) and good
			good = try_repos() and good
			good = try_lambdas( browser ) and good
		finally:
			if not good:
				subprocess.run( [ "docker" , "logs" , "--tail" , "40" , NAME ] , check=False )
			subprocess.run( [ "docker" , "rm" , "--force" , NAME ] , check=False , capture_output=True )
	raise SystemExit( 0 if good else 1 )


if __name__ == "__main__":
	main()
