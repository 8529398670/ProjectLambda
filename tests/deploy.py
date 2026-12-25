"""Runs the scripts in docker/ for real: a host is started, backed up and put back.

tests/sandbox.sh runs it. The scripts work in copies of this folder in which the containers, the
images and the network have names of their own, so the live ones are left alone.
"""

import re
import shutil
import subprocess
import sys
from pathlib import Path

NAME = "projectlambda-deploy-test"
PORT = 7398
ADDRESS = f"http://localhost:{PORT}"
sys.argv[ 1: ] , FOLDER = [ NAME , "" ] , Path( sys.argv[ 1 ] )

import container  # noqa: E402
from container import Browser , check , docker  # noqa: E402

container.ADDRESS = ADDRESS

PROJECT = Path( __file__ ).resolve().parent.parent
LEFT_OUT = [ ".git" , "target" , "data" , ".run" , "node_modules" , "config.yaml" , "secret.key*" ]
SETTINGS = f"""
address: {ADDRESS}
listen: {{port: {PORT}}}
sandboxes: {{memory: 2GB, cpu: 2, nested: {{memory: 0MB}}}}
docker: {{network: {NAME}, subnet: 172.31.28.0/24, gateway: 172.31.28.1}}
backups: {{to: {FOLDER / "drive"}}}
"""


def run( folder , *words , text="" ):
	"""Runs a script of a copy, and gives whether it worked, with everything that was said."""
	# The timer for the backups belongs to the live host, so there is no systemd here.
	path = f"{FOLDER / 'bin'}:/usr/local/bin:/usr/bin:/bin"
	env = { "PATH": path , "HOME": str( Path.home() ) , "RCLONE_CONFIG": "/dev/null" }
	done = subprocess.run(
		words , cwd=folder , env=env , input=text , check=False , text=True ,
		stdout=subprocess.PIPE , stderr=subprocess.STDOUT , timeout=900 ,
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
	names = folder / "docker/lib.sh"
	text , found = re.subn( r"(?m)^(container|image|runner)=projectlambda" , rf"\1={NAME}" , names.read_text() )
	if found != 3:
		raise SystemExit( "docker/lib.sh gives the names in another way now" )
	names.write_text( text )
	return folder


def sign_in( folder ):
	return Browser( re.search( r"http\S+" , must( folder , "docker/host.sh" , "owner-link" ) )[ 0 ] )


def clean_up():
	for name in ( NAME , f"{NAME}-runner" ):
		subprocess.run( [ "docker" , "rm" , "--force" , name ] , check=False , capture_output=True )
	subprocess.run( [ "docker" , "network" , "rm" , NAME ] , check=False , capture_output=True )
	for image in ( NAME , f"{NAME}-runner" ):
		found = docker( "image" , "ls" , "--quiet" , image ).split()
		if found:
			subprocess.run( [ "docker" , "image" , "rm" , "--force" , *found ] , check=False , capture_output=True )


def try_restore( first ):
	"""All of it is gone but the backups and the saved keys."""
	browser = sign_in( first )
	browser.send( "setup.finish" , input={ "name": "Sam" , "instance": "Home" } )
	keys = must( first , "docker/host.sh" , "save-keys" )
	browser.send( "keys.confirm" , input={ "code": re.search( r"code: (.+)" , keys )[ 1 ] } )
	must( first , "docker/backup.sh" )
	docker( "rm" , "--force" , NAME , f"{NAME}-runner" )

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
		must( first , "docker/run.sh" )
		good = try_restore( first )
		good = try_program() and good
	finally:
		if not good:
			subprocess.run( [ "docker" , "logs" , "--tail" , "40" , NAME ] , check=False )
		# The data belongs to the users of the containers.
		words = [ "run" , "--rm" , "--volume" , f"{FOLDER}:/all" , "alpine:3.24" , "rm" , "-rf" ]
		docker( *words , *( f"/all/{name}" for name in ( "first" , "second" , "drive" , "bin" , "program" ) ) )
		clean_up()
	raise SystemExit( 0 if good else 1 )


if __name__ == "__main__":
	main()
