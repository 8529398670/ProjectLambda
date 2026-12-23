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
REPOS = "repos: {images: {folder: /tests/images}, bad-images: {folder: /tests/bad-images}}\n"
# Enough for a build and two calls.
SANDBOXES = "sandboxes: {memory: 2GB, cpu: 2, nested: {memory: 0MB}}\n"
SMALL = "builds: {time: 20s, download: 20MB, disk: 300MB}\n"


def build( name ):
	"""Builds one, and gives whether it worked, with everything that was said."""
	started = time.monotonic()
	words = [ "docker" , "exec" , NAME , "/app/host" , "build" , name ]
	done = subprocess.run( words , check=False , capture_output=True , text=True , timeout=280 )
	print( f"       {name} took {time.monotonic() - started:.0f} s" )
	return done.returncode == 0 , done.stdout + done.stderr


def built( name ):
	worked , said = build( name )
	return check( f"{name} is built" , worked or said[ -3000: ] , True )


def try_good( browser ):
	def call( name , answer_of="result" , **given ):
		given = { "lambda": f"lambdas/{name}" , "input": given }
		return browser.send( "lambdas.call" , answer_of , path="/images" , input=given )

	good = [ check( "one without an image" , "code" in call( "words" , "error" , text="a" ) , True ) ]
	log = subprocess.run( [ "docker" , "logs" , NAME ] , check=True , capture_output=True ).stderr.decode()
	good.append( check( "the log says why" , "its image is not built yet" in log , True ) )
	# Calls go on during a build.
	with ThreadPoolExecutor( 1 ) as pool:
		film = pool.submit( built , "images/lambdas/film" )
		answers , slowest = [] , 0
		while not film.done():
			started = time.monotonic()
			answers.append( call( "quick" ) )
			slowest = max( slowest , time.monotonic() - started )
			time.sleep( 0.2 )
		good.append( film.result() )
	print( f"       {len( answers )} calls during it, the slowest took {slowest:.1f} s" )
	good.append( check( "calls during a build" , ( len( answers ) > 10 , set( answers ) ) , ( True , { "here" } ) ) )
	good.append( built( "images/lambdas/words" ) )
	if not all( good ):
		return False
	good.append( check( "Python with ffmpeg" , call( "film" , seconds=120 ) , "1,200" ) )
	good.append( check( "Rust" , call( "words" , text="one two three" ) , 3 ) )
	# The second time everything is in the cache.
	started = time.monotonic()
	good.append( built( "images/lambdas/words" ) )
	good.append( check( "the cache is used" , time.monotonic() - started < 15 , True ) )
	return all( good )


def try_bad( browser ):
	good = []
	for name , wanted in {
		"endless": "it took longer than 20s, which builds.time sets" ,
		"downloads": "it downloaded more than 20MB, which builds.download sets" ,
		"writes": "the disk of the build is full, which builds.disk sets" ,
		"site": "example.com is not in builds.hosts" ,
	}.items():
		worked , said = build( f"bad-images/lambdas/{name}" )
		good.append( check( name , not worked and wanted in said or said[ -3000: ] , True ) )
	good.append( check( "machines after that" , machines() , 0 ) )
	# The images are still there after the restart, and nothing of the bad ones reached them.
	given = { "lambda": "lambdas/words" , "input": { "text": "one two" } }
	good.append( check( "an older image" , browser.send( "lambdas.call" , path="/images" , input=given ) , 2 ) )
	good.append( built( "bad-images/lambdas/fine" ) )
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
			docker( "exec" , NAME , "/app/host" , "add-app" , "/tests/images/app.yaml" )
			good = try_good( browser )
			docker( "rm" , "--force" , NAME )
			make_config( config , REPOS + SANDBOXES + SMALL )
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
