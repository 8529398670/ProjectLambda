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
	// What goes wrong can end up in a log.
	const failed = await doc( "docs.set" , { id: `${id}-none` , fields: { title: `${marker} 5` } } ).catch( ( error ) => error );
	if ( !( failed instanceof Error ) ) throw new Error( "a doc was changed that is not there" );
}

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
		check( `${marker}: not in the log` , !log.includes( marker ) );
		check( `${marker}: not in the files` , files.length > 0 && !files.includes( marker ) );
		// An ID is known to the host in both modes, so this shows that the search works.
		check( `${marker}: the records are open` , records.includes( marker.toLowerCase() ) );
		check( `${marker}: ${isReadable ? "in" : "not in"} the records` , records.includes( marker ) === isReadable );
	} finally {
		await host.stop();
	}
}
process.exit( isGood ? 0 : 1 );
