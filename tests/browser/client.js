// A browser without a window: the shell's own files, running in Node. What it sends
// is sealed by the same lines that seal it in a browser.
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import path from "node:path";
import vm from "node:vm";

const shell = path.join( import.meta.dirname , "../../shell" );
const read = ( name ) => readFile( path.join( shell , name ) , "utf8" );

// The library looks for these when it is not in a browser.
Object.assign( globalThis , { self: globalThis , __dirname: "." , require: createRequire( import.meta.url ) } );
for ( const name of [ "vendor/sodium.js" , "js/known_answers.js" , "js/crypto.js" ] ) vm.runInThisContext( await read( name ) );
const Crypt = vm.runInThisContext( "Crypt" );
await Crypt.start();
if ( Crypt.trouble ) throw new Error( `the shell's checks failed: ${Crypt.trouble}` );

const files = await Promise.all( [ "device" , "connection" , "transport" ].map( ( name ) => read( `js/${name}.js` ) ) );
// Each client gets a connection of its own from this.
const load = new Function( "Text" , "navigator" , "fetch" , `${files.join( "\n" )}\nreturn { Device , Connection , Transport };` );

export class Client {
	// open makes one for a host. `place` is where it really is, if that is not its
	// address.
	static async open( address , place = address ) {
		const client = new Client();
		client.cookie = "";
		const go = async ( to , options = {} ) => {
			const headers = { ...options.headers , Origin: address , Cookie: client.cookie };
			const answer = await fetch( place + to , { ...options , headers } );
			client.cookie = answer.headers.get( "Set-Cookie" )?.split( ";" )[ 0 ] ?? client.cookie;
			return answer;
		};
		Object.assign( client , load( { get: ( name ) => name } , { userAgent: "Node" , maxTouchPoints: 0 } , go ) );
		// There is no IndexedDB here.
		const saved = new Map();
		client.Device.change = async ( work ) => work( {
			put: ( value , name ) => saved.set( name , value ),
			get: ( name ) => ( { result: saved.get( name ) } ),
			delete: ( name ) => saved.delete( name ),
			clear: () => saved.clear(),
		} );
		return client;
	}

	async signIn( address ) {
		const { Transport , Device , Connection } = this;
		const parts = new URLSearchParams( address.trim().split( "#" )[ 1 ] );
		Transport.expect( parts.get( "host" ) );
		await Transport.send( "links.use" , { link: parts.get( "link" ) , device: await Device.make() } );
		await Device.keep( Transport.hostKey() );
		// A browser loads the shell again here.
		Connection.end( Connection.current );
		Transport.csrf = ( await Transport.send( "session.me" ) ).csrf;
	}

	send( verb , input ) {
		return this.Transport.send( verb , input );
	}

	ask( request ) {
		return this.Transport.ask( request );
	}
}
