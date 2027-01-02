// Opens each data folder in tests/kept/, which an earlier version wrote, with the program of now:
// every doc, copy, file, job and step has to be there and the same. Then it undoes, does again and
// saves, and opens the folder once more with the program of the push before, because the host goes
// back to that one if an update does not work.
import { execFileSync , spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { mkdir , mkdtemp , readFile , readdir , rename , rm , writeFile } from "node:fs/promises";
import { isDeepStrictEqual } from "node:util";
import { tmpdir } from "node:os";
import path from "node:path";
import { servicesOf } from "./browser/service.js";
import { lookAtBell } from "./kept/bell.js";
import { lookAtClients } from "./kept/clients.js";
import { lookAtIncoming , lookAtSchedules } from "./kept/schedules.js";
import { lookAtLinked } from "./kept/linked.js";
import { lookAtMirrored } from "./kept/mirrored.js";
import { lookAtMoved } from "./kept/moved.js";
import { look , lookAsOther , lookAtPeople , newestSteps , stateOf } from "./kept/look.js";
import { waysOf } from "./kept/safer.js";
import { lookWith } from "./kept/scripts.js";
import { lookAtSite } from "./kept/sites.js";
import { lookAtWritten } from "./kept/written.js";

const root = path.join( import.meta.dirname , ".." );
const folder = path.join( import.meta.dirname , "kept" );
const git = ( ...words ) => execFileSync( "git" , words , { cwd: root , encoding: "utf8" , maxBuffer: 2 ** 30 } ).trim();
// What a program is made of.
const CODE = [ "src" , "crates" , "shell" , "lib" , "config" , "Cargo.toml" , "Cargo.lock" , "build.rs" ];
// For how long the host knows the jobs, a little less than it says.
const JOBS = 29 * 24 * 60 * 60 * 1000;
// The same for what they gave, which the host keeps for a week.
const RESULTS = 6.9 * 24 * 60 * 60 * 1000;

let isGood = true;
const check = ( what , isRight , more = "" ) => {
	console.log( `${isRight ? "ok    " : "WRONG "} ${what}${isRight ? "" : ` ${more}`}` );
	isGood &&= isRight;
};

// before gives a folder with the source and the program of the push before the code that is here.
async function before() {
	const isChanged = git( "status" , "--porcelain" , "--" , ...CODE ) !== "";
	const last = git( "log" , "-1" , "--format=%H" , "--" , ...CODE );
	const commit = isChanged ? last : git( "rev-parse" , `${last}^` );
	const place = path.join( root , "target/before" );
	const tree = path.join( place , commit );
	if ( !existsSync( tree ) ) {
		// Older ones are not needed any more, but what was compiled for them is.
		for ( const name of await readdir( place ).catch( () => [] ) ) if ( name !== "build" ) await rm( path.join( place , name ) , { recursive: true } );
		const making = path.join( place , "source" );
		await mkdir( making , { recursive: true } );
		execFileSync( "tar" , [ "-x" , "-C" , making ] , { input: execFileSync( "git" , [ "archive" , commit ] , { cwd: root , maxBuffer: 2 ** 30 } ) } );
		const quick = { CARGO_TARGET_DIR: path.join( place , "build" ) , CARGO_PROFILE_DEV_DEBUG: "0" };
		execFileSync( "cargo" , [ "build" , "--quiet" , "--locked" , "--bin" , "host" ] , { cwd: making , env: { ...process.env , ...quick } , stdio: "inherit" } );
		await mkdir( path.join( making , "target/debug" ) , { recursive: true } );
		execFileSync( "cp" , [ path.join( place , "build/debug/host" ) , path.join( making , "target/debug/host" ) ] );
		// macOS looks at a new program when it starts for the first time, which can take longer than a test waits.
		execFileSync( path.join( making , "target/debug/host" ) , [ "--help" ] , { stdio: "ignore" } );
		await rename( making , tree );
	}
	return tree;
}

// open starts the program of a tree on a data folder, signs in with the recovery key, does the
// work and stops it. `at` is how often the folder was opened before.
async function open( tree , data , { recovery , other , safer , scripts , bell , schedules , incoming , clients , site , moved , merged , linked , mirrored , written } , at , work ) {
	const { TestHost , Tunnel , freePort } = await import( path.join( tree , "tests/browser/host.js" ) );
	const { Client } = await import( path.join( tree , "tests/browser/client.js" ) );
	const host = new TestHost();
	host.folder = data;
	host.port = await freePort();
	host.tunnel = await Tunnel.open( host.port );
	host.address = host.tunnel.address;
	// Up to version 107 there was nothing to say about signing in.
	const isSafer = safer && existsSync( path.join( tree , "shell/js/second.js" ) );
	// Up to version 129 nothing was connected, and no app ran elsewhere.
	const hasClients = clients && existsSync( path.join( tree , "src/clients" ) );
	await writeFile( path.join( data , "config/config.yaml" ) , `address: ${host.address}\nlisten: {port: ${host.port}}\nsandboxes: {runner: process}\n${hasClients ? servicesOf( "http://127.0.0.1:1" ) : ""}${isSafer ? "signing_in: {passwords: true}\n" : ""}repos:\n  test: {folder: ${JSON.stringify( path.join( tree , "tests/browser/repo" ) )}}\n` );
	await host.launch();
	try {
		const client = await Client.open( host.address , `http://127.0.0.1:${host.port}` );
		await client.signIn( await host.command( "owner-link" ) );
		await client.recover( new Uint8Array( Buffer.from( recovery , "base64" ) ) );
		// Up to version 104 nobody else had keys.
		if ( other && client.Letting ) {
			const found = await lookAsOther( await Client.open( host.address , `http://127.0.0.1:${host.port}` ) , other );
			const problem = differs( other.seen , found );
			check( `${other.seen.name} still opens everything` , !problem , problem );
		}
		if ( isSafer ) {
			const wrong = await waysOf( () => Client.open( host.address , `http://127.0.0.1:${host.port}` ) , host.address , safer , at );
			check( `${safer.name} still signs in with a password, a PIN and a passkey` , wrong.length === 0 , wrong.join( ", " ) );
		}
		// Up to version 120 there were no keys for scripts.
		if ( scripts && existsSync( path.join( tree , "shell/js/api_keys.js" ) ) ) {
			// Up to version 123 there were no connectors.
			if ( !existsSync( path.join( tree , "src/mcp" ) ) ) for ( const one of [ scripts , scripts.seen ] ) delete one.claude;
			const problem = differs( scripts.seen , await lookWith( host.address , scripts ) );
			check( "keys for scripts reach what they did" , !problem , problem );
		}
		// Up to version 124 there were no notifications.
		if ( bell && existsSync( path.join( tree , "shell/js/bell.js" ) ) ) {
			const problem = differs( bell , await lookAtBell( client ) );
			check( "what somebody was told is there" , !problem , problem );
		}
		// Up to version 126 there were no schedules.
		if ( schedules && existsSync( path.join( tree , "src/schedules" ) ) ) {
			const problem = differs( schedules , await lookAtSchedules( client , schedules.instance ) );
			check( "schedules and webhooks are there" , !problem , problem );
		}
		// Up to version 127 nothing came in.
		if ( incoming && existsSync( path.join( tree , "src/hooks/incoming.rs" ) ) ) {
			const problem = differs( incoming.seen , await lookAtIncoming( client ) );
			check( "what comes in has its addresses" , !problem , problem );
		}
		if ( hasClients ) {
			const problem = differs( clients.seen , await lookAtClients( host.address , client , clients.key ) );
			check( "an app that runs elsewhere, and what is connected" , !problem , problem );
		}
		// Up to version 130 there were no public sites. Old versions of one end after 30 days, and the
		// update that waits goes live after a year.
		if ( site && Date.parse( site.seen.times[ 0 ] ) > Date.now() && existsSync( path.join( tree , "src/sites" ) ) ) {
			const found = await lookAtSite( host , client , site );
			const of = ( { texts , times , versions } ) => ( { texts , times , live: versions.find( ( one ) => one.is_live ) } );
			const problem = differs( of( site.seen ) , of( found ) );
			check( "what is public is there" , !problem , problem );
		}
		if ( merged ) {
			const problem = differs( merged.seen , await lookAtMoved( await Client.open( host.address , `http://127.0.0.1:${host.port}` ) , merged ) );
			check( "somebody who was merged has everything" , !problem , problem );
		}
		// Up to version 143 no instances were linked.
		if ( linked && existsSync( path.join( tree , "src/people/linked.rs" ) ) ) {
			const problem = differs( linked.seen , await lookAtLinked( await Client.open( host.address , `http://127.0.0.1:${host.port}` ) , linked ) );
			check( "a guest of a linked instance reaches the same docs" , !problem , problem );
		}
		// Up to version 146 there were no mirrors.
		if ( mirrored && existsSync( path.join( tree , "src/carry/mirrors.rs" ) ) ) {
			const problem = differs( mirrored.seen , await lookAtMirrored( client , mirrored ) );
			check( "both sides of a mirror have the same, and stay in step" , !problem , problem );
		}
		// Up to version 148 everybody could write in every collection.
		if ( written && existsSync( path.join( tree , "src/docs/written.rs" ) ) ) {
			const problem = differs( written.seen , await lookAtWritten( client , written ) );
			check( "what only a lambda writes is there, and it still writes" , !problem , problem );
		}
		// Up to version 139 these tests could not follow somebody who moved.
		if ( moved && client.Carrying ) {
			const problem = differs( moved.seen , await lookAtMoved( await Client.open( host.address , `http://127.0.0.1:${host.port}` ) , moved ) );
			check( "somebody who moved has everything" , !problem , problem );
		}
		return await work( client , await client.page( "/test" ) );
	} finally {
		await host.halt();
		host.tunnel.close();
	}
}

// differs says where two values are not the same.
function differs( one , other , place = "" ) {
	if ( isDeepStrictEqual( one , other ) ) return "";
	if ( !one || !other || typeof one !== "object" || typeof other !== "object" ) return `${place}: ${JSON.stringify( one )?.slice( 0 , 200 )} is now ${JSON.stringify( other )?.slice( 0 , 200 )}`;
	for ( const name of new Set( [ ...Object.keys( one ) , ...Object.keys( other ) ] ) ) {
		const found = differs( one[ name ] , other[ name ] , `${place}/${name}` );
		if ( found ) return found;
	}
	return `${place}: in another order`;
}

function compare( what , was , now ) {
	for ( const [ part , value ] of Object.entries( was ) ) {
		// Each time that it is opened, one more browser signs in.
		const found = part === "devices" ? now.devices.filter( ( { id } ) => value.some( ( known ) => known.id === id ) ) : now[ part ];
		const problem = differs( value , found , part );
		check( `${what}: ${part}` , !problem , problem );
	}
}

// change saves something in both modes, also in docs that are there.
async function change( client , page ) {
	const doc = ( verb , input ) => client.doc( page , verb , { collection: "cards" , ...input } );
	for ( const mode of [ "sealed" , "readable" ] ) {
		await doc( "docs.set" , { id: `${mode}-one` , fields: { after: [ 1 ] } } );
		await doc( "docs.delete" , { id: `${mode}-back` } );
		await doc( "docs.restore" , { id: `${mode}-gone` } );
		await doc( "files.put" , { doc: `${mode}-made` , file: new File( [ `${mode} added` ] , "Added.txt" , { type: "text/plain" } ) } );
	}
	await doc( "docs.create" , { id: "new" , data: { title: "New" } } );
}

async function test( name , old ) {
	const data = await mkdtemp( path.join( tmpdir() , "kept-" ) );
	try {
		execFileSync( "tar" , [ "-xzf" , path.join( folder , `${name}.tar.gz` ) , "-C" , data ] );
		const { recovery , accounts = [] , other , safer , scripts , bell , schedules , incoming , clients , site , moved , merged , linked , mirrored , written , people , seen , steps } = JSON.parse( await readFile( path.join( data , "kept.json" ) , "utf8" ) );
		if ( Date.now() - Date.parse( seen.steps[ 0 ].at ) > JOBS ) delete seen.jobs , delete seen.results;
		// Each of them can go at any moment from then on.
		if ( Date.now() - Date.parse( seen.steps[ 0 ].at ) > RESULTS ) delete seen.results;
		const after = await open( root , data , { recovery , other , safer , scripts , bell , schedules , incoming , clients , site , moved , merged , linked , mirrored , written } , 0 , async ( client , page ) => {
			compare( `${name} with this program` , seen , await look( client , page , accounts ) );
			if ( people ) {
				const problem = differs( people.seen , await lookAtPeople( client , people.instance ) );
				check( `${name}: people, invites and rights` , !problem , problem );
				// For 30 days it can go back.
				if ( people.changed && Date.now() - Date.parse( seen.steps[ 0 ].at ) < JOBS ) {
					const { count } = await client.send( "everyone.undo" , { direction: "undo" } );
					check( `${name}: a change of several people goes back` , count === people.changed , `${count} of ${people.changed}` );
				}
			}
			const newest = await stateOf( client , page );
			for ( let at = newestSteps - 1; at >= 0; at-- ) {
				await client.step( page , "undo" );
				const problem = differs( steps[ at ] , await stateOf( client , page ) );
				check( `${name}: undone ${newestSteps - at}` , !problem , problem );
			}
			for ( let at = 0; at < newestSteps; at++ ) await client.step( page , "redo" );
			const problem = differs( newest , await stateOf( client , page ) );
			check( `${name}: done again` , !problem , problem );
			await change( client , page );
			return look( client , page , accounts );
		});
		// Two shells do not fit into one process.
		await writeFile( path.join( data , "after.json" ) , JSON.stringify( { name , recovery , accounts , other , safer , scripts , bell , schedules , incoming , clients , site , moved , merged , linked , mirrored , written , after } ) );
		const [ code ] = await once( spawn( process.execPath , [ import.meta.filename , old , data ] , { stdio: "inherit" } ) , "exit" );
		isGood &&= code === 0;
	} finally {
		// On a busy machine something that the host began can still write there for a moment.
		await rm( data , { recursive: true , maxRetries: 5 , retryDelay: 500 } );
	}
}

// goBack opens with the program before what this one wrote, and goes on with it.
async function goBack( tree , data ) {
	const { name , recovery , accounts , other , safer , scripts , bell , schedules , incoming , clients , site , moved , merged , linked , mirrored , written , after } = JSON.parse( await readFile( path.join( data , "after.json" ) , "utf8" ) );
	await open( tree , data , { recovery , other , safer , scripts , bell , schedules , incoming , clients , site , moved , merged , linked , mirrored , written } , 1 , async ( client , page ) => {
		// Up to version 103 there was one account only. With several, it opens any of them.
		const hasOthers = client.addAccount !== undefined;
		if ( !hasOthers && accounts.length > 0 ) return check( `${name} with the program before: it opens` , page.me.id !== undefined );
		if ( !hasOthers ) delete after.others;
		// The test browser of version 115 does not look at what the owner picked.
		if ( !client.Picks && after.picked ) return check( `${name} with the program before: it opens` , page.me.id !== undefined );
		// Version 109 opens docs that are shared, and does not say who has them.
		if ( !client.Sharing ) {
			delete after.members;
			for ( const doc of after.docs ) delete doc.can;
		}
		// Version 111 knows neither links nor drop boxes.
		if ( !client.Links ) for ( const part of [ "links" , "boxes" ] ) delete after[ part ];
		compare( `${name} with the program before` , after , await look( client , page , hasOthers ? accounts : [] ) );
		if ( client.step ) {
			const newest = await stateOf( client , page );
			for ( const direction of [ "undo" , "redo" ] ) for ( let left = 5; left > 0; left-- ) await client.step( page , direction );
			const problem = differs( newest , await stateOf( client , page ) );
			check( `${name}: undone and done again by the program before` , !problem , problem );
		}
		await client.doc( page , "docs.set" , { collection: "cards" , id: "sealed-one" , fields: { last: true } } );
	});
}

if ( process.argv.length > 2 ) {
	await goBack( ...process.argv.slice( 2 ) );
	process.exit( isGood ? 0 : 1 );
}
const old = await before();
const names = ( await readdir( folder ) ).filter( ( name ) => name.endsWith( ".tar.gz" ) ).map( ( name ) => name.slice( 0 , -".tar.gz".length ) ).sort();
if ( names.length === 0 ) throw new Error( "there is no kept data" );
await Promise.all( names.map( ( name ) => test( name , old ) ) );
process.exit( isGood ? 0 : 1 );
