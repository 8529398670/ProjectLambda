"""Builds images of lambdas with both containers, over the real network, and calls them.

tests/sandbox.sh starts the runner and builds the image first. The container and its data are
thrown away.
"""

import subprocess
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from container import NAME , SCRATCH , Browser , check , docker , machines , make_config , run_host

APPS = Path( __file__ ).resolve().parent / "apps"
REPOS = "repos: {images: {folder: /tests/images}}\n"
WITH_BAD = "repos: {images: {folder: /tests/images}, bad-images: {folder: /tests/bad-images}}\n"
# Enough for a build and two calls.
SANDBOXES = "sandboxes: {memory: 2GB, cpu: 2, nested: {memory: 0MB}}\n"
SMALL = "builds: {time: 20s, download: 20MB, disk: 300MB}\n"


def run( *words ):
	"""Runs a command of the host, and gives whether it worked, with everything that was said."""
	started = time.monotonic()
	words = [ "docker" , "exec" , NAME , "/app/host" , *words ]
	done = subprocess.run( words , check=False , capture_output=True , text=True , timeout=400 )
	print( f"       {' '.join( words[ 4: ] )} took {time.monotonic() - started:.0f} s" )
	return done.returncode == 0 , done.stdout + done.stderr


def built( name , *more ):
	worked , said = run( "build" , name , *more )
	return check( f"{name} is built" , worked or said[ -3000: ] , True )


def try_good( browser ):
	def call( name , answer_of="result" , **given ):
		given = { "lambda": f"lambdas/{name}" , "input": given }
		return browser.send( "lambdas.call" , answer_of , path="/images" , input=given )

	good = []
	# Calls go on during a build.
	with ThreadPoolExecutor( 1 ) as pool:
		film = pool.submit( built , "images/lambdas/film" , "--fresh" )
		answers , slowest = [] , 0
		while not film.done():
			started = time.monotonic()
			answers.append( call( "quick" ) )
			slowest = max( slowest , time.monotonic() - started )
			time.sleep( 0.2 )
		good.append( film.result() )
	print( f"       {len( answers )} calls during it, the slowest took {slowest:.1f} s" )
	good.append( check( "calls during a build" , ( len( answers ) > 10 , set( answers ) ) , ( True , { "here" } ) ) )
	if not all( good ):
		return False
	good.append( check( "Python with ffmpeg" , call( "film" , seconds=120 ) , "1,200" ) )
	good.append( check( "Rust" , call( "words" , text="one two three" ) , 3 ) )
	# A fresh build began with an empty cache, and the second time everything is in it.
	good.append( built( "images/lambdas/words" ) )
	started = time.monotonic()
	good.append( built( "images/lambdas/words" ) )
	good.append( check( "the cache is used" , time.monotonic() - started < 15 , True ) )
	return all( good )


def try_bad( browser ):
	_ , states = run( "releases" , "--wait" )
	good = [ check( "one that is fine" , "live     bad-images/lambdas/fine" in states or states , True ) ]
	for name , wanted in {
		"endless": "it took longer than 20s, which builds.time sets" ,
		"downloads": "it downloaded more than 20MB, which builds.download sets" ,
		"writes": "a step failed. The end of its log says why. "
			"It said: the disk of the build is full, which builds.disk sets" ,
	}.items():
		line = f"failed   bad-images/lambdas/{name}: its image is not built: {wanted}"
		good.append( check( name , line in states or states , True ) )
	worked , said = run( "build" , "bad-images/lambdas/site" )
	wanted = "example.com is not in builds.hosts"
	good.append( check( "site" , not worked and wanted in said or said[ -3000: ] , True ) )
	# Those of lambdas that were called before can be kept ready, but no build is left.
	good.append( check( "machines after that" , machines() <= 3 , True ) )
	# The images are still there after the restart, and nothing of the bad ones reached them.
	given = { "lambda": "lambdas/words" , "input": { "text": "one two" } }
	good.append( check( "an older image" , browser.send( "lambdas.call" , path="/images" , input=given ) , 2 ) )
	return all( good )


def main():
	good = False
	SCRATCH.mkdir( exist_ok=True )
	with tempfile.TemporaryDirectory( dir=SCRATCH ) as folder:
		config = Path( folder )
		try:
			make_config( config , REPOS + SANDBOXES )
			run_host( config , APPS )
			browser = sign_in()
			browser.send( "setup.finish" , input={ "name": "Sam" , "instance": "Home" } )
			worked , said = run( "releases" , "--wait" )
			good = check( "all of them are live" , worked or said , True )
			docker( "exec" , NAME , "/app/host" , "add-app" , "/tests/images/app.yaml" )
			good = try_good( browser ) and good
			docker( "rm" , "--force" , NAME )
			make_config( config , WITH_BAD + SANDBOXES + SMALL )
			run_host( config , APPS )
			good = try_bad( sign_in() ) and good
		finally:
			if not good:
				subprocess.run( [ "docker" , "logs" , "--tail" , "40" , NAME ] , check=False )
			subprocess.run( [ "docker" , "rm" , "--force" , NAME ] , check=False , capture_output=True )
	raise SystemExit( 0 if good else 1 )


def sign_in():
	return Browser( docker( "exec" , NAME , "/app/host" , "owner-link" ).split()[ -1 ] )


if __name__ == "__main__":
	main()
