// Tries the connector for Claude with programs that are not the host's own, and with 5,000 docs.
//
//	node tests/connector.js [folder with the official checking tool]
//	node tests/connector.js --serve <file>
//
// The second writes the settings for `claude --mcp-config` into a file, and goes on until Ctrl+C, so
// that a real Claude can be asked to use the app.
import { execFile } from "node:child_process";
import { createServer , request as sendOn } from "node:http";
import { writeFile } from "node:fs/promises";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { TestHost } from "./browser/host.js";

const MANY = 5000;
// Most time for an answer about so many, in milliseconds. It takes a fifth of that.
const MOST = 1000;

// What the checking tool has for a server that only has tools. The rest is about abilities that the
// host does not have, or asks for tools that only its own example has.
const SCENARIOS = {
	"2025-06-18": [ "server-initialize" , "ping" , "tools-list" ],
	"2025-11-25": [ "server-initialize" , "ping" , "tools-list" , "dns-rebinding-protection" ],
	"2026-07-28": [ "server-stateless" , "tools-list" , "caching" , "http-header-validation" , "dns-rebinding-protection" ],
};

// What the tool finds missing in these, because the host does not have it at all: prompts, resources,
// and the tools of the tool's own example.
const NOT_THERE = new Set( [
	"sep-2549-prompts-list-caching-hints",
	"sep-2549-resources-list-caching-hints",
	"sep-2549-resources-templates-list-caching-hints",
	"sep-2575-http-server-no-independent-requests-on-stream",
	"sep-2575-missing-capability-http-400",
	"sep-2575-server-no-log-without-loglevel",
	"sep-2575-server-rejects-undeclared-capability",
]);

// connect makes a key for the test app as the screen does.
async function connect( host ) {
	const { client } = host;
	const page = await client.page( "/test" );
	const { id , key } = await client.send( "api_keys.make" , { name: "Tried" , connector: true , accounts: [ page.me.id ] , app: page.app.id } );
	await client.Granting.grantOn( page , key , { cards: true , reports: false } , false );
	return { id , key , address: `${host.address}/_host/mcp/test` };
}

async function use( { key , address } , name , input ) {
	const answer = await fetch( address , {
		method: "POST",
		headers: { "Content-Type": "application/json" , "X-Api-Key": key , "MCP-Protocol-Version": "2025-11-25" },
		body: JSON.stringify( { jsonrpc: "2.0" , id: 1 , method: "tools/call" , params: { name , arguments: input } } ),
	});
	const { result , error } = await answer.json();
	if ( error || result.isError ) throw new Error( `${name}: ${error?.message ?? result.content[ 0 ].text}` );
	return JSON.parse( result.content[ 0 ].text );
}

// many has so many docs that nobody could read them one after the other.
async function many( connector ) {
	const collection = "cards";
	const parts = Array.from( { length: MANY / 100 } , ( _ , part ) => part );
	for ( const part of parts ) {
		const docs = Array.from( { length: 100 } , ( _ , at ) => ( { data: { title: `Card ${part * 100 + at}` , list: [ "todo" , "doing" , "done" ][ at % 3 ] , place: at } } ) );
		await use( connector , "create_docs" , { collection , docs } );
	}
	const timed = async ( what , name , input ) => {
		const start = performance.now();
		const found = await use( connector , name , { collection , ...input } );
		const took = performance.now() - start;
		console.log( `${what}: ${Math.round( took )} ms` );
		if ( took > MOST ) throw new Error( `${what} takes too long` );
		return found;
	};
	await timed( "the first look" , "query_docs" , { count: true , limit: 1 } );
	const { items , count } = await timed( "finding one" , "query_docs" , { where: { field: "title" , op: "is" , value: "Card 4321" } , count: true } );
	if ( count !== 1 || items[ 0 ].data.title !== "Card 4321" ) throw new Error( `it found ${count}` );
	const found = await timed( "a search" , "query_docs" , { search: { text: "card 499" , fields: [ "title" ] } , count: true , limit: 5 } );
	if ( found.count !== 11 ) throw new Error( `the search found ${found.count}` );
	await timed( "the first page" , "list_docs" , {} );
}

// open puts the key into every request, because the checking tool cannot send one. What says that it
// goes to this address goes on to the host's own.
async function open( { key , address } ) {
	const to = new URL( address );
	const server = createServer( ( request , answer ) => {
		const own = `localhost:${server.address().port}`;
		const headers = Object.fromEntries( Object.entries( request.headers ).map( ( [ name , value ] ) => [ name , [ "host" , "origin" ].includes( name ) ? value.replace( own , to.host ) : value ] ) );
		const on = sendOn( to , { method: request.method , headers: { ...headers , authorization: `Bearer ${key}` } } , ( got ) => {
			answer.writeHead( got.statusCode , got.headers );
			got.pipe( answer );
		});
		on.on( "error" , () => request.socket.destroy() );
		request.pipe( on );
	});
	await new Promise( ( resolve ) => server.listen( 0 , "127.0.0.1" , resolve ) );
	return server;
}

async function check( folder , connector ) {
	const server = await open( connector );
	const program = path.join( folder , "node_modules/.bin/conformance" );
	const tries = Object.entries( SCENARIOS ).flatMap( ( [ version , names ] ) => names.map( ( name ) => [ version , name ] ) );
	const run = ( [ version , name ] ) => new Promise( ( resolve ) => {
		const words = [ "server" , "--url" , `http://localhost:${server.address().port}/mcp` , "--scenario" , name , "--spec-version" , version ];
		execFile( program , words , { cwd: folder } , ( error , said , wrong ) => {
			const failed = [ ...said.replaceAll( /\u001B\[\d+m/gu , "" ).matchAll( /\[([\w-]+)\s*\] FAILURE/gu ) ].map( ( [ , id ] ) => id );
			const isGood = !error || failed.length > 0 && failed.every( ( id ) => NOT_THERE.has( id ) );
			console.log( `${version} ${name}: ${isGood ? "good" : "FAILED"}` );
			if ( !isGood ) console.log( said + wrong );
			resolve( isGood );
		});
	});
	const good = await Promise.all( tries.map( run ) );
	server.close();
	if ( good.includes( false ) ) throw new Error( "the checking tool found something" );
}

const [ first , file ] = process.argv.slice( 2 );
const host = await TestHost.start();
try {
	const connector = await connect( host );
	if ( first === "--serve" ) {
		await many( connector );
		const { address , key } = connector;
		await writeFile( file , JSON.stringify( { mcpServers: { test: { type: "http" , url: address , headers: { Authorization: `Bearer ${key}` } } } } ) );
		console.log( `${address} is there` );
		const ended = new Promise( ( resolve ) => { process.once( "SIGINT" , resolve ).once( "SIGTERM" , resolve ); } );
		while ( await Promise.race( [ ended.then( () => false ) , sleep( 60_000 , true ) ] ) );
	} else {
		await many( connector );
		if ( first ) await check( first , connector );
	}
} finally {
	await host.stop();
}
