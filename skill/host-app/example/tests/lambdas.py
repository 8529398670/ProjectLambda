"""Runs a lambda against a pretend host, whatever language it is in. For the tests beside this."""

import base64
import hashlib
import json
import subprocess
from functools import cache
from http.server import BaseHTTPRequestHandler , ThreadingHTTPServer
from pathlib import Path
from tempfile import mkdtemp
from threading import Thread

REPO = Path( __file__ ).resolve().parent.parent
LAMBDAS = REPO / "lambdas"
HOST = REPO.parent / "ProjectLambda"


@cache
def program( name ):
	"""Gives the command that starts a lambda, and builds it first if it has to be."""
	folder = LAMBDAS / name
	if ( folder / "main.wasm" ).exists() or ( folder / "main.js" ).exists():
		# The host runs these itself, and here it does so with the same code.
		subprocess.run( [ "cargo" , "build" , "--quiet" , "--locked" ] , cwd=HOST , check=True )
		return [ HOST / "target/debug/host" , "call" , REPO , f"lambdas/{name}" ]
	if ( folder / "Cargo.toml" ).exists():
		target = Path( mkdtemp() )
		command = [ "cargo" , "build" , "--quiet" , "--locked" , "--target-dir" , target ]
		subprocess.run( command , cwd=folder , check=True )
		return [ target / "debug/main" ]
	if ( folder / "go.mod" ).exists():
		target = Path( mkdtemp() ) / "main"
		subprocess.run( [ "go" , "build" , "-o" , target , "." ] , cwd=folder , check=True )
		return [ target ]
	packages = folder / "requirements.txt"
	if packages.exists():
		place = Path.home() / ".cache/projectlambda/tests" / hashlib.sha256( packages.read_bytes() ).hexdigest()
		if not ( place / "done" ).exists():
			subprocess.run( [ "python3" , "-m" , "venv" , "--clear" , place ] , check=True )
			subprocess.run( [ place / "bin/python3" , "-m" , "pip" , "install" , "--quiet" , "-r" , packages ] , check=True )
			( place / "done" ).touch()
		return [ place / "bin/python3" , folder / "main" ]
	return [ folder / "main" ]


class PretendHost( ThreadingHTTPServer ):
	"""Has docs by their collection, and gives them in parts of `part`. A test can give answers of
	its own in `answers`, by the verb: each a function that takes the input and gives a status and
	the rest of the envelope. `files` has the contents of files by their ID. Those that the lambda
	writes come into `written`, by the ID that they got: what it said of the file, and its contents."""

	def __init__( self , docs , answers=None , part=500 , files=None , written=None ):
		super().__init__( ( "127.0.0.1" , 0 ) , Handler )
		self.docs , self.part , self.requests = docs , part , []
		self.files , self.written = files or {} , {} if written is None else written
		self.answers = { "docs.list": self.list } | ( answers or {} )

	def list( self , given ):
		docs = self.docs.get( given[ "collection" ] , [] )
		start = int( given.get( "cursor" ) or 0 )
		end = start + self.part
		return 200 , { "result": { "items": docs[ start:end ] , "next": str( end ) if end < len( docs ) else "" } }


class Handler( BaseHTTPRequestHandler ):
	def do_GET( self ):
		contents = self.server.files[ self.path.removeprefix( "/_host/file/" ) ]
		self.send_response( 200 )
		self.send_header( "Content-Length" , str( len( contents ) ) )
		self.end_headers()
		self.wfile.write( contents )

	def do_POST( self ):
		body = self.rfile.read( int( self.headers[ "Content-Length" ] ) )
		if self.path == "/_host/file":
			about , name = self.headers[ "Host-File" ] , f"written-{len( self.server.written )}"
			about = json.loads( base64.urlsafe_b64decode( about + "=" * ( -len( about ) % 4 ) ) )
			self.server.written[ name ] = ( about , body )
			return self.answer( 200 , { "status": 200 , "result": { "id": name } } )
		request = json.loads( body )
		self.server.requests.append( request )
		status , answer = self.server.answers[ request[ "verb" ] ]( request[ "input" ] )
		self.answer( status , { "status": status , "request_id": request[ "request_id" ] } | answer )

	def answer( self , status , envelope ):
		body = json.dumps( envelope ).encode()
		self.send_response( status )
		self.send_header( "Content-Length" , str( len( body ) ) )
		self.end_headers()
		self.wfile.write( body )

	def log_message( self , *_ ):
		pass


def doc( name , data , revision=1 ):
	return { "id": name , "revision": revision , "data": data }


def call( name , given , docs=None , job=None , time=20 , **options ):
	"""Runs one call, and gives what the lambda answered and the requests it made."""
	with PretendHost( docs or {} , **options ) as host:
		Thread( target=host.serve_forever , args=( 0.01 , ) , daemon=True ).start()
		context = {
			"address": f"http://127.0.0.1:{host.server_port}/_host/api" ,
			"key": "a-key" ,
			"request_id": "a-request" ,
			"action_id": "an-action" ,
		} | ( { "job": job } if job else {} )
		text = json.dumps( { "input": given , "context": context } ) + "\n"
		done = subprocess.run( program( name ) , input=text , capture_output=True , text=True , timeout=time )
		host.shutdown()
	assert done.returncode == 0 , done.stderr
	return json.loads( done.stdout ) , host.requests
