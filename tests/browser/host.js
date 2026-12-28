// Runs a real host with a folder of its own, set up and with the test apps. Other repos use it
// too, with apps of their own.
import { execFile , spawn } from "node:child_process";
import { randomInt } from "node:crypto";
import { mkdir , mkdtemp , readFile , readdir , rm , writeFile } from "node:fs/promises";
import { createServer , request as sendOn } from "node:http";
import { createServer as createSecure } from "node:https";
import { tmpdir } from "node:os";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { promisify } from "node:util";
import { Client } from "./client.js";
import { answerService , servicesOf } from "./service.js";

const here = import.meta.dirname;
const program = path.join( here , "../../target/debug/host" );
const run = promisify( execFile );

// The host's own address and those of two apps, for a host that has names. A browser takes
// the first two for one site and the last one for another.
export const MAIN = "https://lambda.site-one.test";
export const NOTES = "https://notes.site-one.test";
export const TEST = "https://test.site-two.test";

async function listen( server ) {
	await new Promise( ( resolve ) => server.listen( 0 , "127.0.0.1" , resolve ) );
	return server.address().port;
}

export async function freePort() {
	const server = createServer();
	const port = await listen( server );
	await new Promise( ( resolve ) => server.close( resolve ) );
	return port;
}

async function bytesOf( stream ) {
	const parts = [];
	for await ( const part of stream ) parts.push( part );
	return Buffer.concat( parts );
}

// Tunnel stands in for Cloudflare: it takes the browser's requests and hands them
// on. It makes every request one of another visitor, so that the tests do not use
// up what one visitor gets in a minute. Like Cloudflare, it can read and change
// everything: a test sets `meddle` for that.
export class Tunnel {
	// meddle( request , forward ) gives the answer for the browser, or null for none.
	// A request has a path and a body, and an answer has a status, headers and a body.
	meddle = null;

	// stream( events , number ) changes the events of one stream on the way: it gets them one
	// after the other, as an async list of texts, and gives those that go on. An end before
	// the last one is a break.
	stream = null;
	streams = 0;

	// The name of an address whose cookies are lost on the way, if there is one.
	loses = null;

	// Whether there is an answer without the host too, as Cloudflare gives one.
	answersAlone = false;

	// How long each request takes on the way, in milliseconds.
	delay = 0;

	static async open( port ) {
		const tunnel = new Tunnel();
		tunnel.port = port;
		tunnel.server = createServer( ( request , answer ) => {
			// Without the host there is no answer at all.
			tunnel.pass( request , answer ).catch( () => {
				if ( tunnel.answersAlone && !answer.headersSent ) answer.writeHead( 502 ).end( "Bad gateway" ); else request.socket.destroy();
			});
		});
		tunnel.address = `http://localhost:${await listen( tunnel.server )}`;
		return tunnel;
	}

	// serveNames makes the tunnel a proxy too. A browser that uses it finds the host at
	// every https name, as it would if a domain led there.
	async serveNames( folder ) {
		const [ key , cert ] = [ "key.pem" , "cert.pem" ].map( ( name ) => path.join( folder , name ) );
		await run( "openssl" , [ "req" , "-x509" , "-newkey" , "rsa:2048" , "-nodes" , "-days" , "2" , "-subj" , "/CN=site.test" , "-keyout" , key , "-out" , cert ] );
		this.names = createSecure( { key: await readFile( key ) , cert: await readFile( cert ) } , ( request , answer ) => {
			this.pass( request , answer ).catch( () => request.socket.destroy() );
		});
		this.sockets = new Set();
		this.server.on( "connect" , ( request , socket , head ) => {
			this.sockets.add( socket );
			socket.on( "close" , () => this.sockets.delete( socket ) ).on( "error" , () => {} );
			socket.write( "HTTP/1.1 200 OK\r\n\r\n" );
			if ( head.length > 0 ) socket.unshift( head );
			this.names.emit( "connection" , socket );
		});
	}

	async pass( request , answer ) {
		if ( this.delay ) await sleep( this.delay );
		const { method , url , headers } = request;
		if ( this.stream && url === "/_host/sealed-stream" ) return this.passStream( request , answer );
		if ( !this.meddle || !/^\/_host\/(key|connect|sealed|sealed-bytes)$/.test( url ) ) {
			const got = await this.forward( { method , url , headers } , request );
			if ( headers.host === this.loses ) delete got.headers[ "set-cookie" ];
			answer.writeHead( got.statusCode , got.headers );
			// An answer that breaks off at the host does so here too.
			got.once( "close" , () => { if ( !got.complete ) answer.destroy(); } );
			// And a browser that left takes its stream at the host with it.
			answer.once( "close" , () => got.destroy() );
			return got.pipe( answer );
		}
		const body = await bytesOf( request );
		const forward = async ( changed = body ) => {
			const got = await this.forward( { method , url , headers: { ...headers , "content-length": changed.length } } , changed );
			return { status: got.statusCode , headers: got.headers , body: await bytesOf( got ) };
		};
		const got = await this.meddle( { path: url , body , name: headers.host } , forward );
		if ( !got ) return request.socket.destroy();
		answer.writeHead( got.status , { ...got.headers , "content-length": got.body.length } );
		answer.end( got.body );
	}

	async passStream( request , answer ) {
		const { method , url , headers } = request;
		const got = await this.forward( { method , url , headers } , request );
		answer.writeHead( got.statusCode , got.headers );
		// A browser that left takes its stream at the host with it.
		const gone = new Promise( ( resolve ) => answer.once( "close" , () => { got.destroy(); resolve(); } ) );
		got.on( "error" , () => {} );
		async function* events() {
			let text = "";
			for await ( const part of got.iterator( { destroyOnReturn: false } ) ) {
				const parts = ( text + part ).split( "\n\n" );
				text = parts.pop();
				yield* parts;
			}
		}
		for await ( const event of this.stream( events() , ++this.streams ) ) {
			if ( answer.destroyed ) break;
			await Promise.race( [ gone , new Promise( ( resolve ) => answer.write( `${event}\n\n` , resolve ) ) ] );
		}
		if ( got.readableEnded ) return answer.end();
		// What was sent has to arrive before the line breaks.
		await sleep( 50 );
		answer.destroy();
	}

	forward( { method , url , headers } , body ) {
		const visitor = [ 10 , randomInt( 256 ) , randomInt( 256 ) , randomInt( 256 ) ].join( "." );
		return new Promise( ( resolve , reject ) => {
			const options = { host: "127.0.0.1" , port: this.port , method , path: url , headers: { ...headers , "cf-connecting-ip": visitor } };
			const onward = sendOn( options , resolve ).on( "error" , reject );
			if ( Buffer.isBuffer( body ) ) onward.end( body ); else body.pipe( onward );
		});
	}

	close() {
		for ( const socket of this.sockets ?? [] ) socket.destroy();
		this.server.closeAllConnections();
		this.server.close();
	}
}

export class TestHost {
	// start gives one that is set up, or one that nobody has used yet. With isReadable,
	// the host can read every collection, and the owner has signed that. `more` has apps of
	// another repo: its name and folder, the files of its apps, and the addresses of their pages.
	// `signingIn` is what the settings say about that. With hasServices, the settings have two
	// outside services.
	static async start( { isSetUp = true , isReadable = false , hasNames = false , hasBackups = true , more = null , signingIn = "" , requests = 0 , hasServices = false } = {} ) {
		const host = new TestHost();
		host.folder = await mkdtemp( path.join( tmpdir() , "host-" ) );
		host.port = await freePort();
		host.tunnel = await Tunnel.open( host.port );
		host.address = hasNames ? MAIN : host.tunnel.address;
		if ( hasNames ) await host.tunnel.serveNames( host.folder );
		// Stands in for the site that tells the host its own address.
		host.outside = createServer( async ( request , answer ) => {
			if ( !await answerService( request , answer ) ) answer.end( "fl=1\nip=203.0.113.9\n" );
		});
		const outside = await listen( host.outside );
		await mkdir( path.join( host.folder , "config" ) );
		await writeFile( path.join( host.folder , "config/config.yaml" ) , [
			`address: ${host.address}`,
			`listen: {port: ${host.port}}`,
			`sandboxes: {runner: process, own_address: "http://127.0.0.1:${outside}/trace"}`,
			// Every test signs in anew, all from one address, and a fast machine gets to the usual 60.
			`signing_in: ${( signingIn || "{}" ).replace( "{" , signingIn ? "{tries: 1000, " : "{tries: 1000" )}`,
			...( requests ? [ `people: {requests: ${requests}}` ] : [] ),
			...( hasBackups ? [ `backups: {to: ${JSON.stringify( path.join( host.folder , "drive" ) )}}` ] : [] ),
			...( hasServices ? [ servicesOf( `http://127.0.0.1:${outside}` ) ] : [] ),
			"repos:",
			...Object.entries( { test: path.join( here , "repo" ) , ...( more && { [ more.name ]: more.folder } ) } )
				.map( ( [ name , folder ] ) => `  ${name}: {folder: ${JSON.stringify( folder )}}` ),
		].join( "\n" ) );
		await host.launch();
		if ( !isSetUp ) return host;

		const client = await Client.open( host.address , `http://127.0.0.1:${host.port}` );
		await client.signIn( await host.command( "owner-link" ) );
		await client.setUp( "Sam" , "Home" );
		await client.send( "keys.confirm" , { code: await host.saveKeys() } );
		// All tests of an app can run with another level than the one that counts by itself.
		if ( process.env.TEST_LEVEL ) await client.pick( { host: { level: process.env.TEST_LEVEL } } );
		// Pages and lambdas are live once they are checked.
		await host.command( "releases" , "--wait" );
		host.client = client;
		const apps = [ path.join( here , "app.yaml" ) , path.join( here , "hostile.yaml" ) , path.join( here , "notes.yaml" ) , ...( more?.apps ?? [] ) ];
		for ( const [ at , app ] of apps.entries() ) await host.addApp( app , hasNames ? [ TEST , "" , NOTES ][ at ] : "" );
		if ( isReadable ) {
			await host.change( "encryption: end-to-end" , "encryption: host-readable" );
			for ( const page of [ "/test" , "/test/reports" , "/hostile" , "/notes" , ...( more?.pages ?? [] ) ] ) await client.allow( page );
		}
		return host;
	}

	// addApp adds an app, with an address of its own if there is one.
	async addApp( app , address = "" ) {
		if ( !address ) return this.command( "add-app" , app );
		const file = path.join( this.folder , path.basename( app ) );
		await writeFile( file , `${await readFile( app , "utf8" )}\naddress: ${address}\n` );
		return this.command( "add-app" , file );
	}

	// change writes something else in the settings of every collection, and starts the
	// host again.
	async change( from , to ) {
		await this.halt();
		const files = ( await readdir( this.folder , { recursive: true } ) ).filter( ( file ) => /collections\/[^/]+\/config\.yaml$/.test( file ) );
		if ( files.length === 0 ) throw new Error( "there are no collections" );
		for ( const file of files ) {
			const place = path.join( this.folder , file );
			await writeFile( place , ( await readFile( place , "utf8" ) ).replace( from , to ) );
		}
		await this.relaunch();
	}

	// relaunch starts it after it has ended. A message on the old connection could be one
	// that it took before, and the shell does not send such a message again, so the client
	// leaves that connection.
	async relaunch() {
		await this.launch();
		const { Connection } = this.client;
		if ( Connection.current ) Connection.end( Connection.current );
	}

	// launch starts it. With a name nobody gets in before `host open`.
	async launch( name = null ) {
		this.log = "";
		this.process = spawn( program , name ? [ "serve" , "--closed" , name ] : [ "serve" ] , { cwd: this.folder , stdio: [ "ignore" , "pipe" , "pipe" ] } );
		for ( const stream of [ this.process.stdout , this.process.stderr ] ) stream.on( "data" , ( data ) => { this.log += data; } );
		for ( let tries = 0; tries < 200; tries++ ) {
			if ( this.process.exitCode !== null ) break;
			const answer = await fetch( `http://127.0.0.1:${this.port}/_host/health` ).catch( () => null );
			if ( answer?.ok ) return;
			await sleep( 50 );
		}
		throw new Error( `the host did not start:\n${this.log}` );
	}

	// halt stops it. If it is patient, jobs have the time that they get after a real stop.
	async halt( { isPatient = false } = {} ) {
		const ended = new Promise( ( resolve ) => this.process.once( "exit" , resolve ) );
		this.process.kill( "SIGTERM" );
		// A second signal ends it without waiting for connections that are open.
		const timer = setTimeout( () => this.process.kill( "SIGTERM" ) , isPatient ? 60_000 : 500 );
		await ended;
		clearTimeout( timer );
	}

	// kill ends it as a power cut does.
	async kill() {
		const ended = new Promise( ( resolve ) => this.process.once( "exit" , resolve ) );
		this.process.kill( "SIGKILL" );
		await ended;
	}

	async stop() {
		await this.halt();
		this.outside.close();
		this.tunnel.close();
		await rm( this.folder , { recursive: true } );
	}

	async command( ...words ) {
		try {
			return ( await run( program , words , { cwd: this.folder , maxBuffer: 50_000_000 } ) ).stdout.trim();
		} catch ( error ) {
			// What is not live, and why, is in what it wrote.
			throw new Error( `${error.message}\n${error.stdout ?? ""}` , { cause: error } );
		}
	}

	// saveKeys makes the keys that open backups, and gives their code.
	async saveKeys() {
		this.keys = await this.command( "save-keys" );
		return this.keys.split( "code: " ).at( -1 );
	}

	// link makes a sign-in link for the owner. A browser that uses it opens docs, unless
	// nobody has set up the host yet.
	link() {
		return this.client ? this.client.link() : this.command( "owner-link" );
	}
}

// OtherSite is a site that is not the host. It writes down what reaches it.
export class OtherSite {
	static async start() {
		const site = new OtherSite();
		site.hits = [];
		site.server = createServer( ( request , answer ) => {
			site.hits.push( request.url );
			const to = new URL( request.url , "http://other" ).searchParams.get( "frame" );
			answer.setHeader( "Content-Type" , "text/html" );
			answer.setHeader( "Access-Control-Allow-Origin" , "*" );
			answer.end( to ? `<!doctype html><h1>Other</h1><iframe src="${to}"></iframe>` : "<!doctype html><h1>Other</h1>" );
		});
		site.address = `http://127.0.0.1:${await listen( site.server )}`;
		return site;
	}

	stop() {
		this.server.closeAllConnections();
		return new Promise( ( resolve ) => this.server.close( resolve ) );
	}
}
