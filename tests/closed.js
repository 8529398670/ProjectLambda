// Looks at everything that leaves a host: its backups, a sealed export and a packed app. Whoever
// finds them must not see what the owner wrote, what anything is called, or any key. For docs that
// the host cannot read, that is also so for its own disk.
import { execFile } from "node:child_process";
import { appendFile , mkdir , readFile , readdir , writeFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import path from "node:path";
import { TestHost } from "./browser/host.js";

const program = path.join( import.meta.dirname , "../target/debug/host" );
const SECRET = "Marker-secret-value";
const PHRASE = "a long marker phrase";

// say runs a command of the host with something on its stdin, and gives the bytes it wrote.
const say = ( host , words , input = "" ) => new Promise( ( resolve , reject ) => {
	const ran = execFile( program , words , { cwd: host.folder , encoding: "buffer" , maxBuffer: 2 ** 29 } , ( error , out , err ) => error ? reject( new Error( `${words.join( " " )}: ${err}` ) ) : resolve( out ) );
	ran.stdin.end( input );
} );

// deliver does what docker/backup.sh does, with a folder as the place.
async function deliver( host ) {
	const drive = path.join( host.folder , "drive" );
	const sum = async ( name ) => {
		const bytes = await readFile( path.join( drive , name ) );
		return { Path: name , Name: path.basename( name ) , Size: bytes.length , IsDir: false , Hashes: { md5: createHash( "md5" ).update( bytes ).digest( "hex" ) } };
	};
	await mkdir( drive , { recursive: true } );
	for ( let left = 200; left > 0; left-- ) {
		const [ what , name ] = String( await say( host , [ "backup" , "next" ] ) ).trim().split( " " );
		if ( what === "nothing" ) return drive;
		if ( what === "list" ) {
			const found = ( await readdir( drive , { recursive: true , withFileTypes: true } ) ).filter( ( one ) => one.isFile() );
			const all = await Promise.all( found.map( ( one ) => sum( path.relative( drive , path.join( one.parentPath , one.name ) ) ) ) );
			await say( host , [ "backup" , "listed" ] , JSON.stringify( all ) );
		} else if ( what === "send" ) {
			await mkdir( path.dirname( path.join( drive , name ) ) , { recursive: true } );
			await writeFile( path.join( drive , name ) , await say( host , [ "backup" , "read" , name ] ) );
			await say( host , [ "backup" , "done" , name ] , JSON.stringify( await sum( name ) ) );
		} else throw new Error( `the host wants ${what}` );
	}
	throw new Error( "the host always wants more" );
}

let isGood = true;
const check = ( what , isRight , more = "" ) => {
	console.log( `${isRight ? "ok    " : "WRONG "} ${what}${isRight ? "" : ` ${more}`}` );
	isGood &&= isRight;
};

// A key or a text can be there as it is, or in one of these forms.
const forms = ( text ) => {
	const bytes = Buffer.from( text );
	const base = [ 0 , 1 , 2 ].map( ( shift ) => Buffer.concat( [ Buffer.alloc( shift ) , bytes ] ).toString( "base64url" ).slice( shift ? shift + 1 : 0 , -2 ) );
	return [ text , ...base , bytes.toString( "hex" ) , ...( /^[0-9a-f]{64}$/.test( text ) ? [ Buffer.from( text , "hex" ) , Buffer.from( text , "hex" ).toString( "base64url" ) ] : [] ) ];
};
const has = ( bytes , text ) => forms( text ).some( ( form ) => bytes.includes( form ) );

const host = await TestHost.start( { isReadable: process.argv.includes( "readable" ) } );
try {
	await host.halt();
	const instances = path.join( host.folder , "data/instances" );
	for ( const name of await readdir( instances ) ) await appendFile( path.join( instances , name , "config.yaml" ) , `\nsecrets:\n  shop:\n    value: ${SECRET}\n    lambdas: [test/lambdas/docs]\n` );
	await host.relaunch();
	const page = await host.client.page( "/test" );
	const doc = ( verb , input ) => host.client.doc( page , verb , { collection: "cards" , ...input } );
	await doc( "docs.create" , { id: "marker-doc-id" , data: { title: "Marker-title" , "Marker-field": 1 } } );
	await doc( "docs.set" , { id: "marker-doc-id" , fields: { title: "Marker-second" } } );
	await doc( "files.put" , { doc: "marker-doc-id" , file: new File( [ "Marker-content ".repeat( 90 ) ] , "Marker-file.txt" ) , name: "Marker-file.txt" } );
	const labeled = await host.client.answer( page , { verb: "docs.set" , input: { collection: "cards" , id: "marker-doc-id" , fields: { "Marker-went": 1 } } , label: "Marker-label" } );
	if ( labeled.error ) throw new Error( labeled.error.code );
	await doc( "docs.create" , { id: "marker-gone" , data: { title: "Marker-deleted" } } );
	await doc( "docs.delete" , { id: "marker-gone" } );
	const secret = ( await readFile( path.join( host.folder , "config/secret.key" ) , "utf8" ) ).trim();
	const keys = [ ...host.keys.matchAll( /^(?:backup|report|secret): (\S+)$/gm ) ].map( ( [ , key ] ) => key );
	const written = [ "marker-doc-id" , "Marker-title" , "Marker-field" , "Marker-second" , "Marker-content" , "Marker-file" , "marker-gone" , "Marker-deleted" ];

	const all = async ( folder ) => {
		const found = ( await readdir( folder , { recursive: true , withFileTypes: true } ) ).filter( ( one ) => one.isFile() );
		const parts = await Promise.all( found.map( async ( one ) => [ Buffer.from( `${path.join( one.parentPath , one.name )}\n` ) , await readFile( path.join( one.parentPath , one.name ) ) ] ) );
		return { count: found.length , bytes: Buffer.concat( parts.flat() ) };
	};
	const drive = await all( await deliver( host ) );
	const sealed = await say( host , [ "export" , "test" ] , `${PHRASE}\n` );
	const names = [ "Sam" , "cards" , "lambdas/" , "sandboxes" , "title:" ];
	for ( const [ what , bytes ] of [ [ `${drive.count} files of the backups` , drive.bytes ] , [ `an export of ${sealed.length} bytes` , sealed ] ] ) {
		check( `${what}: there is something` , bytes.length > 50_000 );
		const found = [ ...written , ...names , SECRET , PHRASE , secret , ...keys ].filter( ( text ) => text.length > 3 && has( bytes , text ) );
		check( `${what}: nothing of it can be read` , found.length === 0 , found.map( ( text ) => text.slice( 0 , 12 ) ).join() );
		// What is sealed cannot be packed any smaller, and what is not nearly always can.
		const ones = new Array( 256 ).fill( 0 );
		for ( const byte of bytes ) ones[ byte ]++;
		const bits = ones.reduce( ( sum , one ) => one ? sum - one / bytes.length * Math.log2( one / bytes.length ) : sum , 0 );
		check( `${what}: it looks like noise` , bits > 7.98 , bits );
	}
	if ( !process.argv.includes( "readable" ) ) {
		const disk = await all( path.join( host.folder , "data" ) );
		const secrets = [ ...written.filter( ( text ) => !text.startsWith( "marker-" ) ) , "Marker-label" , "Marker-went" ];
		const look = ( what , bytes , control ) => {
			const found = secrets.filter( ( text ) => has( bytes , text ) );
			check( `${what}: no doc, old value, label or file can be read` , found.length === 0 , found.join() );
			check( `${what}: the search works` , bytes.includes( control ) );
		};
		look( `${disk.count} files of its own disk` , disk.bytes , "redb" );
		// With its own key it can open more than that, and this is all that it knows of them. The IDs
		// of docs are no secret there.
		const asked = [ [ "docs.changes" , { collection: "cards" , after: "" } ] , [ "docs.trash" , { collection: "cards" } ] , [ "docs.copies" , { collection: "cards" , id: "marker-doc-id" } ] , [ "files.list" , { collection: "cards" , doc: "marker-doc-id" } ] , [ "actions.list" , {} ] , [ "actions.undo" , { action: ( await host.client.raw( page , "actions.next" , { direction: "undo" } ) ).action } ] ];
		const answers = [];
		for ( const [ verb , input ] of asked ) answers.push( await host.client.raw( page , verb , input ) );
		look( "what the host itself knows" , Buffer.from( JSON.stringify( answers ) ) , "marker-doc-id" );
	}
	const pack = await say( host , [ "pack" , "notes" ] ).catch( ( error ) => error );
	check( "a packed app is made" , Buffer.isBuffer( pack ) , pack.message );
	if ( Buffer.isBuffer( pack ) ) {
		const found = [ ...written , SECRET , PHRASE , secret , ...keys , "Sam" , host.address , host.folder ].filter( ( text ) => has( pack , text ) );
		check( "a packed app has no doc, no name and no key" , found.length === 0 , found.map( ( text ) => text.slice( 0 , 12 ) ).join() );
		check( "but it has the code, so the search works" , pack.includes( "slug: notes" ) );
	}
} finally {
	await host.stop();
}
process.exit( isGood ? 0 : 1 );
