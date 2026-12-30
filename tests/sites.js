// The public site of an app, from the lambda that publishes it to what a visitor gets: the host
// and the site server, with one folder between them.
import { spawn } from "node:child_process";
import { once } from "node:events";
import { chmod , mkdir , readFile , writeFile } from "node:fs/promises";
import { get } from "node:http";
import { createServer } from "node:net";
import path from "node:path";
import { TestHost } from "./browser/host.js";

const SERVER = path.join( import.meta.dirname , "../target/sites/debug/sites" );
const NAME = "localhost";

const pause = ( time ) => new Promise( ( resolve ) => { setTimeout( resolve , time ); } );

let isGood = true;
const check = ( what , isRight , more = "" ) => {
	console.log( `${isRight ? "ok    " : "WRONG "} ${what}${isRight ? "" : ` ${more}`}` );
	isGood &&= isRight;
};

async function freePort() {
	const server = createServer().listen( 0 , "127.0.0.1" );
	await once( server , "listening" );
	const { port } = server.address();
	server.close();
	await once( server , "close" );
	return port;
}

const host = await TestHost.start();
let server;
try {
	const port = await freePort();
	const app = path.join( host.folder , "blog.yaml" );
	const site = `sites:\n  main:\n    address: http://${NAME}:${port}\n    published_by: [test/lambdas/docs]\n`;
	await writeFile( app , ( await readFile( path.join( import.meta.dirname , "browser/app.yaml" ) , "utf8" ) ).replace( "slug: test" , "slug: blog" ).replace( "name: Test" , "name: Blog" ) + site );
	await host.command( "add-app" , app );

	const live = path.join( host.folder , "data/sites/live" );
	await mkdir( live , { recursive: true } );
	const serve = async () => {
		server = spawn( SERVER , [ "serve" , live , "127.0.0.1" , String( port ) , "100000000" , "1000000" ] , { stdio: [ "ignore" , "pipe" , "inherit" ] } );
		await once( server.stdout , "data" );
	};
	await serve();

	const load = ( place , headers = {} ) => new Promise( ( resolve , reject ) => {
		get( { host: "127.0.0.1" , port , path: place , headers: { host: `${NAME}:${port}` , ...headers } , agent: false } , ( answer ) => {
			let text = "";
			answer.setEncoding( "utf8" ).on( "data" , ( part ) => { text += part; } ).on( "end" , () => resolve( { status: answer.statusCode , headers: answer.headers , text } ) );
		}).on( "error" , reject );
	});

	// until waits for something that the server reads from its folder, where it looks each second.
	const until = async ( is ) => {
		for ( let left = 60; left > 0 && !await is(); left-- ) await pause( 50 );
	};
	const settings = async () => ( await host.client.send( "sites.settings" ) ).items[ 0 ];
	const first = await settings();
	const of = { app: first.app , name: first.name };
	const ask = async ( ...requests ) => {
		const page = await host.client.page( "/blog" );
		const all = requests.map( ( [ verb , input ] ) => ( { verb: `sites.${verb}` , input } ) );
		const { answers } = await host.client.raw( page , "lambdas.call" , { lambda: "lambdas/docs" , input: { requests: all } } );
		return answers;
	};
	const publish = async ( items , more = [] ) => {
		const [ begun ] = await ask( [ "begin" , { site: "main" } ] );
		if ( begun.error ) throw new Error( JSON.stringify( begun.error ) );
		const { update } = begun.result;
		const answers = await ask( [ "put" , { update , items } ] , ...more.map( ( [ verb , input ] ) => [ verb , { update , ...input } ] ) , [ "finish" , { update } ] );
		const wrong = answers.find( ( one ) => one.error );
		if ( wrong ) throw new Error( JSON.stringify( wrong.error ) );
	};

	check( "there is nothing before the owner says so" , ( await load( "/" ) ).status === 404 );
	await host.client.send( "sites.allow" , { ...of , sum: first.sum } );
	const text = ( number ) => [ { part: "menu" , text: `<nav>${number}</nav>` } , ...Array.from( { length: 40 } , ( _ , at ) => ( { path: at ? `page-${at}.html` : "index.html" , text: `<!--part:menu--><p>${number}</p>` } ) ) ];
	await publish( [ ...text( 0 ) , { path: "look.css" , text: "p { color: red; }\n".repeat( 200 ) } , { path: "404.html" , text: "Nothing here" } ] , [ [ "redirect" , { from: "/old" , to: "/look.css" } ] ] );
	await until( async () => ( await load( "/" ) ).status === 200 );
	const home = await load( "/" );
	check( "a page with its part" , home.status === 200 && home.text === "<nav>0</nav><p>0</p>" , JSON.stringify( home ) );
	check( "its rules" , home.headers[ "content-security-policy" ]?.includes( "script-src 'self'" ) && home.headers[ "x-content-type-options" ] === "nosniff" && !home.headers[ "set-cookie" ] , JSON.stringify( home.headers ) );
	const again = await load( "/" , { "if-none-match": home.headers.etag } );
	check( "a browser that has it already" , again.status === 304 && again.text === "" );
	const zipped = await load( "/look.css" , { "accept-encoding": "gzip" } );
	check( "text is sent small" , zipped.headers[ "content-encoding" ] === "gzip" && Number( zipped.headers[ "content-length" ] ) < 400 , JSON.stringify( zipped.headers ) );
	const moved = await load( "/old" );
	check( "a redirect" , [ 301 , 308 ].includes( moved.status ) && moved.headers.location === "/look.css" , JSON.stringify( moved ) );
	const none = await load( "/none" );
	check( "its own page for what is not there" , none.status === 404 && none.text === "Nothing here" );
	check( "no other name gets anything" , ( await load( "/" , { host: "other.example.org" } ) ).status === 404 );
	check( "nothing beside the site" , ( await load( `/../${NAME}.json` ) ).status !== 200 && ( await load( `/%2e%2e/${NAME}.json` ) ).status !== 200 );

	// The owner's test comes in through the address, as a visitor does.
	const { found } = await host.client.send( "sites.test" , of );
	check( "the test finds the site" , found === "yes" , found );

	// Every page that anybody loads is one version, whole.
	let [ visits , mixed , back ] = [ 0 , 0 , 0 ];
	let goesOn = true;
	const visitors = Array.from( { length: 4 } , async () => {
		let last = 0;
		while ( goesOn ) {
			const { status , text: got } = await load( `/page-${1 + visits % 39}.html` );
			const [ , menu , body ] = /^<nav>(\d+)<\/nav><p>(\d+)<\/p>$/.exec( got ) ?? [];
			if ( status !== 200 || !menu || menu !== body ) mixed++;
			if ( Number( body ) < last ) back++;
			last = Math.max( last , Number( body ) || 0 );
			visits++;
		}
	});
	for ( let number = 1; number <= 15; number++ ) await publish( text( number ) );
	await until( async () => ( await load( "/" ) ).text.includes( "15" ) );
	check( "the newest is there" , ( await load( "/" ) ).text === "<nav>15</nav><p>15</p>" );

	// The host is gone, and comes back.
	const before = visits;
	await host.halt();
	await pause( 1000 );
	check( "the site is up without the host" , visits > before + 20 );
	await host.relaunch();
	await pause( 1000 );
	goesOn = false;
	await Promise.all( visitors );
	check( `no page of ${visits} was half old, half new or missing` , mixed === 0 , mixed );
	check( "and none was an older one again" , back === 0 , back );

	// A server that starts later has it all.
	server.kill();
	await once( server , "exit" );
	await serve();
	check( "a new server has the site too" , ( await load( "/" ) ).text === "<nav>15</nav><p>15</p>" );
	await host.client.send( "sites.go_back" , { ...of , version: ( await settings() ).live.version - 1 } );
	await until( async () => ( await load( "/" ) ).text.includes( "14" ) );
	check( "the version before is back" , ( await load( "/" ) ).text === "<nav>14</nav><p>14</p>" );

	// What is taken down goes as soon as the disk takes it, and until then the screen says so.
	await chmod( live , 0o555 );
	const [ begun ] = await ask( [ "begin" , { site: "main" } ] );
	const { update } = begun.result;
	const [ , finished ] = await ask( [ "remove" , { update , paths: [ "page-7.html" ] } ] , [ "finish" , { update } ] );
	check( "the lambda hears that it can still be seen" , finished.result?.is_visible === false , JSON.stringify( finished ) );
	check( "and so does the owner" , ( await settings() ).problem?.includes( "Visitors still see it" ) );
	await chmod( live , 0o755 );
	for ( let left = 100; left > 0 && ( await load( "/page-7.html" ) ).status !== 404; left-- ) await pause( 100 );
	check( "it is gone a moment later" , ( await load( "/page-7.html" ) ).status === 404 );
	check( "and nothing is wrong any more" , !( await settings() ).problem );

	// A site that comes back to the file needs a new yes.
	const now = await readFile( app , "utf8" );
	for ( const text of [ now.slice( 0 , now.indexOf( "sites:" ) ) , now ] ) {
		await writeFile( app , text );
		await host.command( "add-app" , app );
	}
	check( "an old yes does not count again" , !( await settings() ).allowed );
} finally {
	server?.kill();
	await chmod( path.join( host.folder , "data/sites/live" ) , 0o755 ).catch( () => {} );
	await host.stop();
}
process.exit( isGood ? 0 : 1 );
