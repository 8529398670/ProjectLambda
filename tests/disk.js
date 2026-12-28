// Looks for docs that only the owner can read in everything the host leaves behind: its
// files, its log, and each record that its secret key opens.
import { execFile } from "node:child_process";
import { appendFile , readFile , readdir } from "node:fs/promises";
import path from "node:path";
import { promisify } from "node:util";
import { TestHost } from "./browser/host.js";

const OPENER = path.join( import.meta.dirname , "../target/debug/examples/open_data" );
// One for docs that the host must not know, and one for those that it can.
const [ HIDDEN , SHOWN ] = [ "Hidden-marker" , "Shown-marker" ];
// The value of a secret, which must stay in the settings.
const SECRET = "Secret-marker";

// addSecret writes one in the settings of the instance.
async function addSecret( host ) {
	await host.halt();
	const folder = path.join( host.folder , "data/instances" );
	// Besides the owner's there is the one for checks.
	for ( const name of await readdir( folder ) ) await appendFile( path.join( folder , name , "config.yaml" ) , `\nsecrets:\n  shop:\n    value: ${SECRET}\n    lambdas: [test/lambdas/docs]\n` );
	await host.relaunch();
}

// use saves docs with a marker in each place that a doc has.
async function use( host , marker ) {
	const page = await host.client.page( "/test" );
	const doc = ( verb , input ) => host.client.doc( page , verb , { collection: "cards" , ...input } );
	const id = marker.toLowerCase();
	await doc( "docs.create" , { id , data: { title: `${marker} 1` , [ `${marker}-field` ]: [ `${marker} 2` ] } } );
	await doc( "docs.set" , { id , fields: { note: `${marker} 3` } } );
	// The note for an undo has what was there before, and what the page calls the change. The shell
	// never sends that for a doc that the host cannot read, but here the host gets it.
	const { error } = await host.client.answer( page , { verb: "docs.set" , input: { collection: "cards" , id , fields: { old: `${marker} 27` } } , label: `${marker} 28` } );
	if ( error ) throw new Error( `the change was not saved: ${error.message}` );
	await doc( "docs.remove" , { id , fields: [ "old" ] } );
	// One that a group has, and one that is shared on its own.
	const { Sharing } = host.client;
	const group = await Sharing.makeGroup( page , { name: `Group of ${id}` , members: [] } );
	await doc( "docs.create" , { id: `${id}-shared` , data: { title: `${marker} 29` } , group: group.id , others_can: "add" } );
	await doc( "docs.set" , { id: `${id}-shared` , fields: { note: `${marker} 30` } } );
	const cards = host.client.Docs.collection( page , { collection: "cards" } , true );
	await Sharing.share( page , cards , id , { with: [ { group: group.id , can: "change" } ] } , {} );
	await doc( "docs.create" , { id: `${id}-gone` , data: { title: `${marker} 4` } } );
	await doc( "docs.delete" , { id: `${id}-gone` } );
	const { items } = await doc( "docs.query" , { where: { field: "note" , op: "is" , value: `${marker} 3` } , search: { text: marker , fields: [ "title" ] } } );
	if ( items.length !== 1 ) throw new Error( "the docs were not saved" );
	await call( host , page , marker , id );
	await work( host , page , marker , id );
	await attach( host , page , marker , id );
	// What goes wrong can end up in a log.
	const failed = await doc( "docs.set" , { id: `${id}-none` , fields: { title: `${marker} 5` } } ).catch( ( error ) => error );
	if ( !( failed instanceof Error ) ) throw new Error( "a doc was changed that is not there" );
}

// call has the marker in all that goes to a lambda and comes from it.
async function call( host , page , marker , id ) {
	const run = ( lambda , input ) => host.client.answer( page , { verb: "lambdas.call" , input: { lambda , input , docs: [ { collection: "cards" , change: true , create: true } ] } , idempotency_key: `${marker} ${JSON.stringify( input ).length}` } );
	const card = ( verb , input ) => ( { verb , input: { collection: "cards" , ...input } } );
	const { result , error } = await run( "lambdas/docs" , { note: `${marker} 6` , requests: [
		card( "docs.query" , { where: { field: "note" , op: "is" , value: `${marker} 3` } } ),
		card( "docs.set" , { id , fields: { lambda: `${marker} 7` } } ),
		card( "docs.create" , { id: `${id}-made` , data: { title: `${marker} 8` } } ),
		card( "docs.create" , { id: `${id}-made` , data: { title: `${marker} 9` } } ),
		{ verb: "logs.write" , input: { message: `${marker} 14` , fields: { more: `${marker} 15` } } },
	] , say: true } );
	const codes = result?.answers.map( ( { error } ) => error?.code ?? "" ).join();
	if ( codes !== ",,,id_taken," ) throw new Error( `the lambda did not work: ${error?.message ?? codes}` );
	const own = JSON.stringify( { error: { code: codeOf( marker ) , message: `${marker} 10` , details: { more: `${marker} 11` } } } );
	const stderr = `${marker} 12\n`;
	for ( const [ input , want ] of [
		[ { stdout: own , stderr } , codeOf( marker ) ],
		[ { stdout: `${marker} 13` , stderr } , "bad_lambda_answer" ],
		[ { stdout: own.slice( 1 ) , stderr , signal: 11 } , "lambda_failed" ],
	]) {
		const { error } = await run( "lambdas/play" , input );
		if ( error?.code !== want ) throw new Error( `the lambda ended with ${error?.code}` );
	}
}

// work has the marker in all that a job gets, says and gives. One that failed says it in its error.
async function work( host , page , marker , id ) {
	const start = async ( input ) => ( await host.client.answer( page , { verb: "lambdas.start" , input: { lambda: "lambdas/worker" , input , docs: [ { collection: "cards" , ids: [ id ] } ] } , idempotency_key: `${marker} ${JSON.stringify( input ).length}` } ) ).job;
	const job = await start( { note: `${marker} 22` , steps: [
		{ say: `${marker} 23` },
		{ verb: "run.save" , input: { note: `${marker} 24` } },
		{ verb: "run.progress" , input: { done: 0.5 , text: `${marker} 25` } },
		{ verb: "run.send" , input: { chunk: `${marker} 26` } },
		{ verb: "docs.get" , input: { collection: "cards" , id } },
		{ crash: 1 },
	]});
	const events = JSON.stringify( await host.client.follow( page , job ) );
	for ( const number of [ 23 , 25 , 26 ] ) if ( !events.includes( `${marker} ${number}` ) ) throw new Error( `the stream has no ${number}: ${events}` );
	const { result } = await host.client.answer( page , { verb: "lambdas.result" , input: { id: job } } );
	if ( !JSON.stringify( result ).includes( `${marker} 3` ) || result.job.note !== `${marker} 24` ) throw new Error( "the job gave something else" );
	const failed = await start( { steps: [ { fail: codeOf( marker ) } ] } );
	await host.client.follow( page , failed );
	const { error } = await host.client.answer( page , { verb: "lambdas.result" , input: { id: failed } } );
	if ( error?.code !== codeOf( marker ) ) throw new Error( `the job failed with ${error?.code}` );
}

// receive has it in what another service sends to a webhook, whose lambda can only add a doc. It gives
// the secret that is in the address.
async function receive( host , page , marker , id ) {
	const account = page.me.id;
	const { apps } = await host.client.send( "my_schedules.choices" , { account } );
	const app = apps.find( ( { lambdas } ) => lambdas.some( ( { name } ) => name === "test/lambdas/hook" ) );
	const { right } = await host.client.send( "hooks.save" , { account , app: app.id , name: "mail" , is_new: true , lambda: "test/lambdas/hook" , collections: { cards: "add" } } );
	if ( right ) await host.client.Granting.allowOn( page , right , [ "cards" ] );
	const { address } = await host.client.send( "hooks.address" , { instance: page.instance.id , name: "mail" } );
	const steps = [ { verb: "docs.create" , input: { collection: "cards" , id: `${id}-sent` , data: { title: `${marker} 31` } } } ];
	const { status } = await fetch( `${address}?q=${marker}-32` , { method: "POST" , headers: { "X-Marker": `${marker} 33` } , body: JSON.stringify( { say: `${marker} 34` , steps } ) } );
	if ( status !== 200 ) throw new Error( `the webhook gave ${status}` );
	// While it runs or waits, it is there in no file as it came.
	const files = Buffer.concat( await filesIn( path.join( host.folder , "data" ) ) );
	const coded = Buffer.from( JSON.stringify( { say: `${marker} 34` } ).slice( 0 , 12 ) ).toString( "base64" );
	if ( files.includes( marker ) || files.includes( coded ) ) throw new Error( "a file has what came in" );
	for ( let left = 200; ; left-- ) {
		const { items } = await host.client.send( "jobs.list" , { limit: 5 } );
		const job = items.find( ( { lambda } ) => lambda === "test/lambdas/hook" );
		if ( job?.state === "finished" ) break;
		if ( left === 0 || job?.state === "failed" ) throw new Error( `the webhook is ${JSON.stringify( job )}` );
		await new Promise( ( resolve ) => { setTimeout( resolve , 100 ); } );
	}
	const { data } = await host.client.doc( page , "docs.get" , { collection: "cards" , id: `${id}-sent` } );
	if ( data.title !== `${marker} 31` ) throw new Error( "the webhook added something else" );
	return address.split( "." ).at( -1 );
}

// attach has the marker in a file, in its name and in its small copy. A page sends one, and a
// lambda opens it and writes another.
async function attach( host , page , marker , id ) {
	const file = ( text ) => new File( [ `${marker} ${text} ` ] , `${marker} 18.txt` );
	const use = ( verb , input ) => host.client.doc( page , verb , input );
	const { id: kept } = await use( "files.put" , { collection: "cards" , doc: id , file: file( 16 ) , copies: { small: file( 17 ) } } );
	const about = { collection: "cards" , doc: id , name: `${marker} 19` };
	const { result , error } = await host.client.answer( page , { verb: "lambdas.call" , input: { lambda: "lambdas/files" , input: { steps: [ { get: kept } , { put: about , text: `${marker} 20 ` , times: 1000 } ] } , docs: [ { collection: "cards" , ids: [ id ] , change: true } ] } } );
	if ( !result?.answers[ 0 ].text?.includes( marker ) || !result.answers[ 1 ].result ) throw new Error( `the lambda had no file: ${error?.message ?? JSON.stringify( result )}` );
	await use( "files.rename" , { file: kept , name: `${marker} 21` } );
	const { blob } = await use( "files.get" , { file: kept , size: "small" } );
	const { items } = await use( "files.list" , { collection: "cards" , doc: id } );
	if ( await blob.text() !== `${marker} 17 ` || items.map( ( { name } ) => name ).join() !== `${marker} 21,${marker} 19` ) throw new Error( "the files are not right" );
}

// open has a lambda open the secret and write it wherever it can.
async function open( host ) {
	const page = await host.client.page( "/test" );
	const requests = [ { verb: "secrets.get" , input: { name: "shop" } } , { verb: "logs.write" , input: { message: `It is ${SECRET}.` } } ];
	const { result } = await host.client.answer( page , { verb: "lambdas.call" , input: { lambda: "lambdas/docs" , input: { requests , say: true } } } );
	if ( result?.answers[ 0 ].result?.value !== SECRET ) throw new Error( "the secret did not open" );
}

// codeOf gives the code of an error that a lambda makes up.
const codeOf = ( marker ) => marker.toLowerCase().replace( "-" , "_" );

async function filesIn( folder ) {
	const found = await readdir( folder , { recursive: true , withFileTypes: true } );
	return Promise.all( found.filter( ( one ) => one.isFile() && one.name !== "config.yaml" ).map( ( { parentPath , name } ) => readFile( path.join( parentPath , name ) ) ) );
}

// leftBy gives all that is left of a host's work, and what its key opens.
async function leftBy( host ) {
	const { log , folder } = host;
	await host.halt();
	try {
		const files = Buffer.concat( await filesIn( path.join( folder , "data" ) ) );
		const { stdout } = await promisify( execFile )( OPENER , [] , { cwd: folder , maxBuffer: 2 ** 28 } );
		return { log , files , records: stdout };
	} finally {
		// One that does not run cannot be stopped.
		await host.relaunch();
	}
}

// lend picks what the host can open by itself, and gives it the keys for that.
async function lend( host , level ) {
	await host.client.pick( { host: { level } } );
	return host.client.give( await host.client.page( "/test" ) );
}

let isGood = true;
const check = ( what , isRight ) => {
	console.log( `${isRight ? "ok    " : "WRONG "} ${what}` );
	isGood &&= isRight;
};

for ( const [ marker , isReadable ] of [ [ HIDDEN , false ] , [ SHOWN , true ] ] ) {
	const host = await TestHost.start( { isReadable } );
	try {
		await addSecret( host );
		await use( host , marker );
		const hook = await receive( host , await host.client.page( "/test" ) , marker , marker.toLowerCase() );
		await open( host );
		const { log , files , records } = await leftBy( host );
		// The log has what a lambda says about docs that the host can read.
		check( `${marker}: ${isReadable ? "in" : "not in"} the log` , [ marker , codeOf( marker ) ].every( ( text ) => log.includes( text ) === isReadable ) );
		check( `${marker}: not in the files` , files.length > 0 && !files.includes( marker ) );
		// An ID is known to the host in both modes, so this shows that the search works.
		check( `${marker}: the records are open` , records.includes( marker.toLowerCase() ) );
		check( `${marker}: ${isReadable ? "in" : "not in"} the records` , records.includes( marker ) === isReadable );
		check( `${marker}: the address of a webhook is in no log or file` , !log.includes( hook ) && !files.includes( hook ) );
		check( `${marker}: a secret is in no log, file or record` , ![ log , files , records ].some( ( place ) => place.includes( SECRET ) ) );
		check( `${marker}: but the lines around it are` , log.includes( "[secret]" ) && records.includes( "It is [secret]." ) );
		if ( isReadable ) continue;
		// The same docs, once the owner picked that the host can open them, and after that.
		check( `${marker}: the host has the keys` , await lend( host , "convenient" ) );
		const lent = await leftBy( host );
		check( `${marker}: in what the lent keys open` , lent.records.includes( `${marker} 3` ) && lent.records.includes( `${marker} 30` ) );
		check( `${marker}: still not in the files` , !lent.files.includes( marker ) );
		for ( const level of [ "balanced" , "private" ] ) {
			await lend( host , level );
			check( `${marker}: not in the records with ${level} after it` , !( await leftBy( host ) ).records.includes( marker ) );
		}
	} finally {
		await host.stop();
	}
}
process.exit( isGood ? 0 : 1 );
