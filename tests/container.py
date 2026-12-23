"""Runs lambdas in the container, with the limits that docker/run.sh sets.

scripts/test.sh builds the image first. The container and its data are thrown away.
"""

import json
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

IMAGE = "projectlambda:test"
NAME = "projectlambda-test"
PORT = 7399
ADDRESS = f"http://localhost:{PORT}"
APPS = Path( __file__ ).resolve().parent / "browser"
# Docker on macOS sees the project, but not the usual place for temporary files.
SCRATCH = APPS.parent.parent / "target"
TIMEOUTS = 200


def docker( *words ):
     done = subprocess.run( [ "docker" , *words ] , check=True , capture_output=True , text=True )
     return done.stdout.strip()


def send( verb , answer_of="result" , cookie=None , **request ):
     headers = { "Content-Type": "application/json" , "Origin": ADDRESS }
     if cookie:
          headers[ "Cookie" ] = cookie
     body = json.dumps( { "verb": verb , **request } ).encode()
     sent = urllib.request.Request( f"{ADDRESS}/_host/api" , body , headers )
     try:
          with urllib.request.urlopen( sent , timeout=110 ) as answer:
               envelope = json.load( answer )
               if verb == "links.use":
                    return answer.headers[ "Set-Cookie" ].split( ";" )[ 0 ]
     except urllib.error.HTTPError as error:
          envelope = json.load( error )
     if answer_of not in envelope:
          raise SystemExit( f"{verb}: {envelope}" )
     return envelope[ answer_of ]


def start( folder ):
     # The container's user has a number of its own, and has to read these.
     folder.chmod( 0o755 )
     mount = f"{folder}:/app/config"
     docker( "run" , "--rm" , "--user" , "0:0" , "-v" , mount , IMAGE , "config" , "init" )
     settings = f"address: {ADDRESS}\nlisten: {{port: {PORT}}}\n"
     settings += "repos: {test: {folder: /tests/repo}, test-apps: {folder: ./test-apps}}\n"
     ( folder / "config.yaml" ).write_text( settings )
     script = "chmod 644 /app/config/*"
     docker( "run" , "--rm" , "--user" , "0:0" , "-v" , mount , "--entrypoint" , "sh" , IMAGE , "-c" , script )
     docker(
          "run" , "--detach" , "--name" , NAME , "--init" , "--stop-timeout" , "20" ,
          "--publish" , f"127.0.0.1:{PORT}:{PORT}" ,
          "--volume" , f"{mount}:ro" , "--volume" , f"{APPS}:/tests:ro" ,
          "--tmpfs" , "/app/data:uid=10001,gid=10001,mode=700" ,
          "--read-only" , "--tmpfs" , "/tmp:rw,noexec,nosuid,nodev,size=64m" ,
          "--cap-drop" , "ALL" , "--security-opt" , "no-new-privileges:true" ,
          "--memory" , "512m" , "--memory-swap" , "512m" , "--cpus" , "1" , "--pids-limit" , "128" ,
          IMAGE ,
     )  # fmt: skip
     for _ in range( 100 ):
          try:
               urllib.request.urlopen( f"{ADDRESS}/_host/health" ).close()
               return
          except OSError:
               time.sleep( 0.1 )
     raise SystemExit( "the host did not start" )


def open_pages():
     link = docker( "exec" , NAME , "/app/host" , "owner-link" ).split( "#link=" )[ 1 ].split()[ 0 ]
     cookie = send( "links.use" , input={ "link": link } )
     csrf = send( "session.me" , cookie=cookie , input={} )[ "csrf" ]
     send( "setup.finish" , cookie=cookie , csrf=csrf , input={ "name": "Sam" , "instance": "Home" } )
     docker( "exec" , NAME , "/app/host" , "add-app" , "/tests/app.yaml" )
     docker( "exec" , NAME , "/app/host" , "add-app" , "/app/test-apps/setup/todo.yaml" )
     paths = ( { "path": path } for path in ( "/test" , "/todo" ) )
     return [ send( "session.open_page" , cookie=cookie , input=path )[ "key" ] for path in paths ]


def processes():
     return len( docker( "top" , NAME , "-eo" , "pid,stat,args" ).splitlines() ) - 1


def check( what , found , wanted ):
     print( f"{'ok    ' if found == wanted else 'WRONG '} {what}: {found}" )
     return found == wanted


def try_todo( key ):
     """The app that is in the image itself."""
     for number , title in enumerate( ( "Milk" , "Bread" ) , start=1 ):
          data = { "title": title , "list": "todo" , "order": number , "done": False }
          send( "docs.create" , key=key , input={ "collection": "cards" , "data": data } )
     given = { "lambda": "lambdas/sort-list" , "input": { "list": "todo" , "by": "title" } }
     return check( "sorting a list" , send( "lambdas.call" , key=key , input=given ) , { "moved": 2 } )


def try_lambdas( key ):
     def call( name , answer_of="result" , **given ):
          given = { "lambda": f"lambdas/{name}" , "input": given }
          return send( "lambdas.call" , answer_of , key=key , input=given )

     before = processes()
     temporary = docker( "exec" , NAME , "ls" , "/tmp" )
     create = { "verb": "docs.create" , "input": { "collection": "notes" , "data": {} } }
     good = [
          check( "a lambda" , call( "echo" , a=1 )[ "input" ] , { "a": 1 } ) ,
          check( "its request" , call( "docs" , requests=[ create ] )[ "answers" ][ 0 ][ "status" ] , 200 ) ,
     ]
     # Four run at once, and none may wait so long that it gets no turn.
     with ThreadPoolExecutor( 16 ) as pool:
          errors = pool.map( lambda _: call( "sleeper" , "error" ) , range( TIMEOUTS ) )
          ends = { ( error[ "code" ] , error[ "source" ] ) for error in errors }
     good += [
          check( f"{TIMEOUTS} timeouts" , ends , { ( "timed_out" , "lambda" ) } ) ,
          check( "processes, as before" , processes() , before ) ,
          check( "temporary files, as before" , docker( "exec" , NAME , "ls" , "/tmp" ) , temporary ) ,
          check( "a lambda after that" , call( "echo" , a=2 )[ "input" ] , { "a": 2 } ) ,
     ]
     with ThreadPoolExecutor( 1 ) as pool:
          last = pool.submit( call , "sleeper" , "error" )
          time.sleep( 0.3 )
          docker( "stop" , NAME )
          good.append( check( "a lambda during a stop" , last.result()[ "source" ] , "lambda" ) )
     good.append( check( "exit code" , docker( "inspect" , "-f" , "{{.State.ExitCode}}" , NAME ) , "0" ) )
     return all( good )


def main():
     good = False
     SCRATCH.mkdir( exist_ok=True )
     with tempfile.TemporaryDirectory( dir=SCRATCH ) as folder:
          try:
               start( Path( folder ) )
               test_key , todo_key = open_pages()
               good = try_todo( todo_key ) and try_lambdas( test_key )
          finally:
               if not good:
                    subprocess.run( [ "docker" , "logs" , "--tail" , "40" , NAME ] , check=False )
               subprocess.run( [ "docker" , "rm" , "--force" , NAME ] , check=False , capture_output=True )
     raise SystemExit( 0 if good else 1 )


main()
