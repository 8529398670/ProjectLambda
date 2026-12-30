"""Tries which images docker/run.sh starts, and which of those that were sent it forgets.

It needs no Docker: a folder has a file for each image. scripts/test.sh runs this.
"""

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

PROJECT = Path( __file__ ).resolve().parent.parent
KINDS = [ "host" , "tests" , "runner" , "sites" ]
# Each file has when its image was made.
DOCKER = r"""#!/usr/bin/env bash
cd "$IMAGES"
case "$1 $2" in
	"image inspect") [ -f "$3" ] ;;
	"image rm") shift 2; rm "$@" ;;
	"image ls") for one in projectlambda-shipped:*; do [ "$( cat "$one" )" -ge "$( cat "${4#before=}" )" ] || echo "${one#*:}"; done ;;
	"tag "*) cp "$2" "$3" ;;
	"info "*) ;;
	*) echo "docker $*" >>calls; exit 1 ;;
esac
"""


def main():
	with tempfile.TemporaryDirectory() as folder:
		folder = Path( folder )
		images , code , bin = folder / "images" , folder / "code" , folder / "bin"
		images.mkdir()
		bin.mkdir()
		shutil.copytree( PROJECT / "docker" , code / "docker" )
		( bin / "docker" ).write_text( DOCKER )
		( bin / "docker" ).chmod( 0o755 )
		env = { "PATH": f"{bin}:{os.environ[ 'PATH' ]}" , "IMAGES": str( images ) , "HOME": str( folder ) , "GIT_CONFIG_NOSYSTEM": "1" }

		def run( *words ):
			done = subprocess.run( words , cwd=code , env=env , stdin=subprocess.DEVNULL , capture_output=True , text=True )
			return done.returncode == 0 , done.stdout + done.stderr

		def git( *words ):
			good , said = run( "git" , "-c" , "user.name=a" , "-c" , "user.email=a@example.com" , *words )
			assert good , said
			return said.strip()

		def commit():
			git( "add" , "." )
			git( "commit" , "--quiet" , "--allow-empty" , "--message" , "one" )
			return git( "rev-parse" , "HEAD" )

		def send( full , at , kinds=KINDS ):
			for kind in kinds:
				# The site server is the same one for all of them.
				( images / f"projectlambda-shipped:{kind}-{full}" ).write_text( "1" if kind == "sites" else str( at ) )

		def script( what ):
			return run( "bash" , "-euo" , "pipefail" , "-c" , f"source docker/lib.sh; {what}" )[ 0 ]

		def names():
			return { one.name.split( ":" )[ 1 ] for one in images.glob( "projectlambda-shipped:*" ) }

		git( "init" , "--quiet" )
		first , second , third = commit() , commit() , commit()
		git( "checkout" , "--quiet" , second )
		assert not script( "use_shipped" ) , "there is none"
		send( second , 20 , KINDS[ :3 ] )
		assert not script( "use_shipped" ) , "one is missing"
		assert not list( images.glob( "*:next" ) ) , "none is taken if one is missing"
		send( second , 20 )
		assert script( "use_shipped" ) , "all are there"
		assert ( images / "projectlambda-runner:next" ).read_text() == "20"
		( code / "data" ).mkdir()
		( code / "data/new" ).write_text( "x" )
		assert script( "use_shipped" ) , "what Git does not know is no change"
		with ( code / "docker/lib.sh" ).open( "a" ) as file:
			file.write( "# another\n" )
		assert not script( "use_shipped" ) , "a folder with changes has none"
		git( "checkout" , "--quiet" , "." )

		send( first , 10 )
		send( third , 30 )
		assert script( "forget_shipped" )
		assert names() == { f"{kind}-{full}" for kind in KINDS for full in [ second , third ] } , names()

		git( "checkout" , "--quiet" , first )
		assert not ( images / "calls" ).exists() , ( images / "calls" ).read_text()
		if Path( "/dev/kvm" ).exists():
			good , said = run( "docker/run.sh" )
			assert not good and "no images were sent" in said , said
		good , said = run( "docker/ship.sh" )
		assert not good and "projectlambda.ship-to" in said , said
		git( "config" , "projectlambda.ship-to" , "nowhere.invalid" )
		good , said = run( "docker/ship.sh" )
		assert not good and "cannot be reached" in said , said
	print( "the images that were sent are used, and only for their commit" )


if __name__ == "__main__":
	sys.exit( main() )
