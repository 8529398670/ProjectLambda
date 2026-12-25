"""Ends docker/swap.sh at each of its steps, and looks whether everything is right again.

It needs no Docker: the calls of the script come here. scripts/test.sh runs this.
"""

import copy
import os
import signal
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from contextlib import suppress
from pathlib import Path

PROJECT = Path( __file__ ).resolve().parent.parent
HOST , RUNNER = "projectlambda" , "projectlambda-runner"
START = r"""
set -euo pipefail
# In a shell of its own, because a signal waits for the end of a program.
docker() (
	stdin=""
	[ "$1 $2" != "exec --interactive" ] || IFS= read -r -d "" stdin || true
	{ printf "%s\037" "$@"; printf "%s\036" "$stdin"; } >&"$ASK"
	IFS=$'\037' read -r -d $'\036' code said <&"$ANSWER" || exit 1
	[ -z "$said" ] || printf "%s\n" "$said"
	exit "$code"
)
timeout() { shift; "$@"; }
# Nothing gets better by waiting here.
sleep() { :; }
seq() { echo 1; }
source docker/lib.sh
source docker/swap.sh
parts="$( mktemp -d )"
data_dir=/data sandboxes_memory=1 sandboxes_cpu=1 updating_check=60 port=1
docker_network=n docker_bind_address=b docker_memory=1 docker_cpus=1 docker_pids=1
start_runner() { docker run --name "$1" --restart "${6:-unless-stopped}" "$2"; }
watch_the_end
recover
"""
NEW = START + "stamp=new-1\ntake_the_place\n"
PREVIOUS = START + "go_to_previous\n"


def container( version , stamp="" , restart="unless-stopped" ):
	return { "version": version , "stamp": stamp , "restart": restart , "running": False , "closed": False , "soon": False , "ending": False }


class Ended( Exception ):
	"""The answer to a call: how it ended, and what it said."""


def end( code=0 , said="" ):
	raise Ended( code , said )


class Docker:
	"""Stands in for Docker. It knows only what the two scripts ask for, and notes anything else.
	At the call that `stop_at` says it ends the script, before or after it does what was asked."""

	def __init__( self , old , new , before=None ):
		"""A machine with a host that runs, and the images of the next one."""
		self.opened = "" if old == "ancient" else "old-1"
		self.containers = { HOST: container( old , self.opened ) , RUNNER: container( old ) }
		for one in self.containers.values():
			one[ "running" ] = True
		if before:
			self.containers[ f"{HOST}-previous" ] = container( before , "before-1" )
			self.containers[ f"{RUNNER}-previous" ] = container( before )
		self.images = { f"{HOST}:next": new , f"{RUNNER}:next": new }
		self.wrong , self.went_back = [] , None
		self.calls = self.stop_at = 0
		self.how , self.before = signal.SIGKILL , False

	def note( self , what ):
		self.wrong.append( what )
		end( 1 )

	def begin( self , name ):
		one = self.containers[ name ]
		if one[ "running" ]:
			return
		for other , there in self.containers.items():
			if there[ "running" ] and ( "runner" in other ) == ( "runner" in name ):
				self.note( f"{name} is started beside {other}" )
		one[ "running" ] = one[ "version" ] != "exits"
		# A host that was told its name lets nobody in before it was opened.
		one[ "closed" ] = bool( one[ "stamp" ] ) and self.opened != one[ "stamp" ]
		one[ "soon" ] = one[ "ending" ] = False

	def execute( self , name , command , stdin ):
		one = self.containers.get( name )
		if not one or not one[ "running" ]:
			end( 1 )
		version = one[ "version" ]
		if command == [ "help" ]:
			end( 0 , "serve" if version == "ancient" else "serve stop-soon close try-live open went-back" )
		if version == "ancient":
			self.note( f"the ancient host was asked for {command}" )
		match command:
			case [ "backup" , "local" ]:
				end( 1 if version == "full" else 0 )
			case [ "stop-soon" ]:
				one[ "soon" ] = True
			case [ "close" ]:
				one[ "closed" ] = one[ "ending" ] = True
			case [ "try-live" ]:
				if not one[ "closed" ]:
					self.note( "an open host was tried" )
				end( 1 if version == "broken" else 0 )
			case [ "open" ]:
				if one[ "ending" ]:
					end( 1 )
				self.opened = one[ "stamp" ] or self.opened
				one[ "closed" ] = one[ "soon" ] = False
			case [ "went-back" ]:
				self.went_back = ( version , stdin )
			case [ "config" , "shell" ]:
				end( 0 , "updating_check=60" )
			case [ "version" ]:
				end( 0 , version )
			case _:
				self.note( f"exec {command}" )

	def inspect( self , form , name ):
		one = self.containers.get( name )
		if not one:
			end( 1 )
		health = "healthy" if one[ "running" ] and one[ "version" ] != "silent" else "starting"
		running = str( one[ "running" ] ).lower()
		end( 0 , {
			"{{.Id}}": "id" ,
			"{{.Image}}": one[ "version" ] ,
			"{{.State.Running}}": running ,
			"{{.State.Running}} {{.State.Health.Status}}": f"{running} {health}" ,
			"{{.State.Status}} {{.RestartCount}}": "running 0" if one[ "running" ] else "exited 0" ,
			"{{.State.Health.Status}}": health ,
			"{{.HostConfig.RestartPolicy.Name}}": one[ "restart" ] ,
			'{{index .Config.Labels "stamp"}}': one[ "stamp" ] ,
			'{{range .Mounts}}{{if eq .Destination "/app/data"}}{{.Source}}{{end}}{{end}}': "/data" ,
		}[ form ] )  # fmt: skip

	def run( self , words ):
		if "--rm" in words:
			end( 0 , self.opened )
		given = dict( zip( words , words[ 1: ] , strict=False ) )
		name = given[ "--name" ]
		if name in self.containers:
			self.note( f"{name} is there already" )
		image = next( word for word in words if word in self.images )
		stamp = given.get( "--label" , "" ).removeprefix( "stamp=" )
		self.containers[ name ] = container( self.images[ image ] , stamp , given[ "--restart" ] )
		self.begin( name )

	def do( self , words , stdin ):
		there = self.containers
		match words:
			case [ "container" , "inspect" , "--format" , form , name ]:
				self.inspect( form , name )
			case [ "run" , *rest ]:
				self.run( rest )
			case [ "exec" , "--interactive" , name , "/app/host" , *command ] | [ "exec" , name , "/app/host" , *command ]:
				self.execute( name , command , stdin )
			case [ "start" , name ] if name in there:
				self.begin( name )
			case [ "restart" , name ] if name in there:
				there[ name ][ "running" ] = False
				self.begin( name )
			case [ "stop" , name ] if name in there:
				there[ name ][ "running" ] = False
			case [ "rename" , name , to ] if name in there and to not in there:
				there[ to ] = there.pop( name )
			case [ "rm" , "--force" , name ] if name in there:
				del there[ name ]
			case [ "update" , "--restart" , how , name ] if name in there:
				there[ name ][ "restart" ] = how
			case [ "tag" , one , to ]:
				self.images[ to ] = self.images.get( one , one )
			case [ "logs" , *_ ] | [ "image" , "rm" , *_ ]:
				pass
			case _:
				self.note( " ".join( words ) )

	def answer( self , line , process ):
		*words , stdin = line.split( "\x1f" )
		self.calls += 1
		is_last = self.calls == self.stop_at
		code , said = 0 , ""
		if not ( is_last and self.before ):
			try:
				self.do( words , stdin )
			except Ended as ended:
				code , said = ended.args
		if is_last and self.how == signal.SIGKILL:
			os.killpg( process.pid , signal.SIGKILL )
		elif is_last:
			os.kill( process.pid , self.how )
		return f"{code}\x1f{said}\x1e".encode()

	@staticmethod
	def read( ask ):
		"""One call, or nothing once the script has ended. Each waits for its answer."""
		line = b""
		while not line.endswith( b"\x1e" ):
			more = os.read( ask , 65536 )
			if not more:
				return ""
			line += more
		return line.decode()[ :-1 ]

	def serve( self , script ):
		"""Runs a script to its end, or to the call where it is stopped, and gives its errors."""
		ask , to_ask = os.pipe()
		answer , to_answer = os.pipe()
		env = os.environ | { "ASK": str( to_ask ) , "ANSWER": str( answer ) }
		with tempfile.TemporaryFile( "w+" ) as errors:
			process = subprocess.Popen(
				[ "bash" , "-c" , script ] , cwd=PROJECT , env=env , pass_fds=[ to_ask , answer ] ,
				stdin=subprocess.DEVNULL , stdout=subprocess.DEVNULL , stderr=errors , start_new_session=True ,
			)  # fmt: skip
			os.close( to_ask )
			os.close( answer )
			while line := self.read( ask ):
				# One that was killed reads nothing any more.
				with suppress( BrokenPipeError ):
					os.write( to_answer , self.answer( line , process ) )
			os.close( ask )
			os.close( to_answer )
			process.wait()
			errors.seek( 0 )
			return errors.read()


def problems( docker , wanted ):
	"""What is not as it has to be once the script has ended by itself."""
	all_of = docker.containers
	found = list( docker.wrong )
	found += [ f"{name} is left" for name in all_of if name.endswith( "-old" ) ]
	pair = [ all_of.get( name ) for name in ( HOST , RUNNER ) ]
	if None in pair or not all( one[ "running" ] and one[ "restart" ] == "unless-stopped" for one in pair ):
		return [ *found , "the host and its runner do not both run" ]
	host , runner = pair
	if host[ "version" ] != runner[ "version" ]:
		found.append( f"the host is {host[ 'version' ]} and its runner {runner[ 'version' ]}" )
	if host[ "closed" ] or host[ "soon" ]:
		found.append( "nobody gets in" )
	if host[ "version" ] not in wanted:
		found.append( f"{host[ 'version' ]} is up, and not {wanted}" )
	return found


def one_case( case ):
	name , docker , script , wanted , how , before , at = case
	docker = copy.deepcopy( docker )
	docker.stop_at , docker.how , docker.before = at , how , before
	errors = docker.serve( script )
	calls = docker.calls
	# Once people were let in, what they saved is only in that version.
	wanted = { "new-1": [ "good" ] , "before-1": [ "before" ] }.get( docker.opened , wanted )
	if at and how == signal.SIGKILL:
		docker.stop_at = 0
		errors += docker.serve( START )
	found = problems( docker , wanted )
	if docker.went_back and docker.went_back[ 0 ] != "old":
		found.append( f"{docker.went_back[ 0 ]} was told why" )
	where = f"{name}, {how.name} {'before' if before else 'after'} call {at}" if at else name
	return calls , [ f"{where}: {one}\n{errors[ -600: ]}" for one in found ] , docker


def main():
	# What there is, what is done, and which versions can be up after a stop and after none.
	scenarios = [
		( "a good one" , Docker( "old" , "good" , "before" ) , NEW , [ "old" ] , [ "good" ] ) ,
		( "the first of these" , Docker( "ancient" , "good" ) , NEW , [ "ancient" ] , [ "good" ] ) ,
		( "one that fails its check" , Docker( "old" , "broken" , "before" ) , NEW , [ "old" ] , [ "old" ] ) ,
		( "one that ends" , Docker( "old" , "exits" ) , NEW , [ "old" ] , [ "old" ] ) ,
		( "one that never answers" , Docker( "old" , "silent" ) , NEW , [ "old" ] , [ "old" ] ) ,
		( "one without a backup" , Docker( "full" , "good" ) , NEW , [ "full" ] , [ "full" ] ) ,
		( "the one before" , Docker( "old" , "good" , "before" ) , PREVIOUS , [ "old" ] , [ "before" ] ) ,
		( "a bad one before" , Docker( "old" , "good" , "broken" ) , PREVIOUS , [ "old" ] , [ "old" ] ) ,
	]
	is_told = { "one that fails its check" , "one that ends" , "one that never answers" , "a bad one before" }
	kill , term = signal.SIGKILL , signal.SIGTERM
	failed , cases = [] , []
	for name , docker , script , wanted , end in scenarios:
		calls , found , after = one_case( ( name , docker , script , end , kill , False , 0 ) )
		failed += found
		if ( after.went_back is not None ) != ( name in is_told ):
			failed.append( f"{name}: the old host heard {after.went_back}" )
		for at in range( 1 , calls + 1 ):
			for how , before in ( ( kill , True ) , ( kill , False ) , ( term , False ) ):
				cases.append( ( name , docker , script , wanted , how , before , at ) )
	with ThreadPoolExecutor( os.cpu_count() or 2 ) as pool:
		for _ , found , _ in pool.map( one_case , cases ):
			failed += found
	for one in failed[ :12 ]:
		print( one )
	print( f"{len( cases )} ways to end a deploy, {len( failed )} of them wrong" )
	raise SystemExit( 1 if failed or len( cases ) < 300 else 0 )


if __name__ == "__main__":
	main()
