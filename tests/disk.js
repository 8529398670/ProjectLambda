// Looks for docs that only the owner can read in everything the host leaves behind: its
// files, its log, and each record that its secret key opens.
import { execFile } from "node:child_process";
import { readFile , readdir } from "node:fs/promises";
import path from "node:path";
import { promisify } from "node:util";
import { TestHost } from "./browser/host.js";

const OPENER = path.join( import.meta.dirname , "../target/debug/examples/open_data" );
// One for docs that the host must not know, and one for those that it can.
const [ HIDDEN , SHOWN ] = [ "Hidden-marker" , "Shown-marker" ];

// use saves docs with a marker in each place that a doc has.
async function use( host , marker ) {
	const page = await host.client.page( "/test" );
	const doc = ( verb , input ) => host.client.doc( page , verb , { collection: "cards" , ...input } );
	const id = marker.toLowerCase();
	await doc( "docs.create" , { id , data: { title: `${marker} 1` , [ `${marker}-field` ]: [ `${marker} 2` ] } } );
	await doc( "docs.set" , { id , fields: { note: `${marker} 3` } } );
	await doc( "docs.create" , { id: `${id}-gone` , data: { title: `${marker} 4` } } );
	await doc( "docs.delete" , { id: `${id}-gone` } );
	const { items } = await doc( "docs.query" , { where: { field: "note" , op: "is" , value: `${marker} 3` } , search: { text: marker , fields: [ "title" ] } } );
	if ( items.length !== 1 ) throw new Error( "the docs were not saved" );
	await call( host , page , marker , id );
	// What goes wrong can end up in a log.
	const failed = await doc( "docs.set" , { id: `${id}-none` , fields: { title: `${marker} 5` } } ).catch( ( error ) => error );
	if ( !( failed instanceof Error ) ) throw new Error( "a doc was changed that is not there" );
}

// call has the marker in all that goes to a lambda and comes from it.
async function call( host , page , marker , id ) {
	const run = ( lambda , input ) => host.client.answer( page , { verb: "lambdas.call" , input: { lambda , input , docs: [ { collection: "cards" , change: true , create: true } ] } } );
	const card = ( verb , input ) => ( { verb , input: { collection: "cards" , ...input } } );
	const { result , error } = await run( "lambdas/docs" , { note: `${marker} 6` , requests: [
		card( "docs.query" , { where: { field: "note" , op: "is" , value: `${marker} 3` } } ),
		card( "docs.set" , { id , fields: { lambda: `${marker} 7` } } ),
		card( "docs.create" , { id: `${id}-made` , data: { title: `${marker} 8` } } ),
		card( "docs.create" , { id: `${id}-made` , data: { title: `${marker} 9` } } ),
	] } );
	const codes = result?.answers.map( ( { error } ) => error?.code ?? "" ).join();
	if ( codes !== ",,,id_taken" ) throw new Error( `the lambda did not work: ${error?.message ?? codes}` );
	const own = JSON.stringify( { error: { code: codeOf( marker ) , message: `${marker} 10` , details: { more: `${marker} 11` } } } );
	const stderr = `${marker} 12\n`;
	for ( const [ input , want ] of [
		[ { stdout: own , stderr } , codeOf( marker ) ],
		[ { stdout: `${marker} 13` , stderr } , "bad_lambda_answer" ],
		[ { stdout: own.slice( 1 ) , stderr , signal: 11 } , "lambda_failed" ],
	] ) {
		const { error } = await run( "lambdas/play" , input );
		if ( error?.code !== want ) throw new Error( `the lambda ended with ${error?.code}` );
	}
}

// codeOf gives the code of an error that a lambda makes up.
const codeOf = ( marker ) => marker.toLowerCase().replace( "-" , "_" );

async function filesIn( folder ) {
	const found = await readdir( folder , { recursive: true , withFileTypes: true } );
	return Promise.all( found.filter( ( one ) => one.isFile() ).map( ( { parentPath , name } ) => readFile( path.join( parentPath , name ) ) ) );
}

// leftBy gives all that is left of a host's work, and what its key opens.
async function leftBy( host ) {
	const { log , folder } = host;
	await host.halt();
	const files = Buffer.concat( await filesIn( path.join( folder , "data" ) ) );
	const { stdout } = await promisify( execFile )( OPENER , [] , { cwd: folder , maxBuffer: 2 ** 28 } );
	await host.launch();
	return { log , files , records: stdout };
}

let isGood = true;
const check = ( what , isRight ) => {
	console.log( `${isRight ? "ok    " : "WRONG "} ${what}` );
	isGood &&= isRight;
};

for ( const [ marker , isReadable ] of [ [ HIDDEN , false ] , [ SHOWN , true ] ] ) {
	const host = await TestHost.start( { isReadable } );
	try {
		await use( host , marker );
		const { log , files , records } = await leftBy( host );
		// The log has what a lambda says about docs that the host can read.
		check( `${marker}: ${isReadable ? "in" : "not in"} the log` , [ marker , codeOf( marker ) ].every( ( text ) => log.includes( text ) === isReadable ) );
		check( `${marker}: not in the files` , files.length > 0 && !files.includes( marker ) );
		// An ID is known to the host in both modes, so this shows that the search works.
		check( `${marker}: the records are open` , records.includes( marker.toLowerCase() ) );
		check( `${marker}: ${isReadable ? "in" : "not in"} the records` , records.includes( marker ) === isReadable );
	} finally {
		await host.stop();
	}
}
process.exit( isGood ? 0 : 1 );
