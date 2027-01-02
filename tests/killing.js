// Kills the host at any moment while schedules, a trigger, webhooks, a mirror and publishing go on. Each
// has to run once after that, nothing that was answered may be lost, both sides of the mirror have the
// same docs once, and a site is the old or the new one:
//
//   node tests/killing.js <how often> <what the moments come from>
import { access , readFile , writeFile } from "node:fs/promises";
import { request } from "node:http";
import path from "node:path";
import { TestHost } from "./browser/host.js";
import { allowFor } from "./browser/mover.js";
import { randomly } from "./browser/random.js";

const ROUNDS = Number( process.argv[ 2 ] ?? 6 );
const pause = ( time ) => new Promise( ( resolve ) => { setTimeout( resolve , time ); } );
const random = randomly( Number( process.argv[ 3 ] ?? Date.now() % 100_000 ) );
const host = await TestHost.start( { hasNames: true , requests: 100000 } );
// Rounds go on, up to this many, until the host was stopped in each of these moments.
const MOST = ROUNDS * 3;
const MOMENTS = [ "unsure" , "missed" , "sitesOld" , "sitesNew" ];
const wrong = [];
const seen = { acked: 0 , unsure: 0 , missed: 0 , early: 0 , sitesNew: 0 , sitesOld: 0 , finished: 0 , mirrored: 0 };
try {
	const file = path.join( host.folder , "blog.yaml" );
	let text = ( await readFile( path.join( import.meta.dirname , "browser/app.yaml" ) , "utf8" ) ).replace( "slug: test" , "slug: blog" ).replace( "name: Test" , "name: Blog" ) + "sites:\n";
	for ( let at = 0; at < MOST; at++ ) text += `  s${at}:\n    address: https://s${at}.site.example\n    published_by: [test/lambdas/docs]\n`;
	await writeFile( file , text );
	await host.command( "add-app" , file );
	for ( const one of ( await host.client.send( "sites.settings" ) ).items ) await host.client.send( "sites.allow" , { app: one.app , name: one.name , sum: one.sum } );
	await host.change( "encryption: end-to-end" , "encryption: host-readable" );
	await host.client.allow( "/blog" );
	const me = ( await host.client.send( "accounts.list" ) ).items[ 0 ].id;
	const app = ( await host.client.send( "my_schedules.choices" , { account: me } ) ).apps.find( ( one ) => one.name === "Blog" ).id;
	const made = await host.client.send( "hooks.save" , { name: "shop" , account: me , app , lambda: "test/lambdas/hook" , collections: { cards: "change" } , per_minute: 6000 } );
	const instance = made.instance?.id ?? made.instance ?? ( await host.client.page( "/blog" , me ) ).instance.id;
	const { address } = await host.client.send( "hooks.address" , { instance , name: "shop" } );
	const hook = `http://127.0.0.1:${host.port}${new URL( address ).pathname}`;
	let page = await host.client.page( "/blog" , me );
	await host.client.raw( page , "schedules.save" , { name: "watch" , lambda: "lambdas/echo" , changes: "cards" , collections: { cards: "read" } } );
	await host.client.raw( page , "schedules.save" , { name: "minutely" , lambda: "lambdas/docs" , cron: "* * * * *" , collections: { cards: "read" } , input: { requests: [] } } );
	const beside = await host.client.addAccount( instance , "Beside" );
	await allowFor( host.client , beside , "/blog" );
	// The browser of the owner says once which key is theirs, when it is opened.
	await host.client.OwnerKey.keepUp( host.client.Owner.found );
	const { items: people } = await host.client.send( "mirrors.people" , { from: me } );
	await host.client.Mirrors.offer( me , people.find( ( { id } ) => id === beside ) , { kind: "all" } , "" , true );
	const begun = Date.now();
	let started = 0;
	const add = ( id ) => ( { verb: "docs.create" , input: { collection: "cards" , id , data: { title: id } } } );
	const ask = async ( ...requests ) => ( await host.client.raw( await host.client.page( "/blog" , me ) , "lambdas.call" , { lambda: "lambdas/docs" , input: { requests } } ) ).answers;
	const allOf = async ( get ) => {
		const found = [];
		for ( let cursor = ""; ; ) {
			const { items , next } = await get( cursor );
			found.push( ...items );
			if ( !next ) return found;
			cursor = next;
		}
	};
	const known = new Map();
	const paged = () => allOf( ( cursor ) => host.client.send( "jobs.list" , { limit: 100 , ...cursor && { cursor } } ) );
	const jobs = async () => {
		for ( const one of ( await host.client.send( "jobs.list" , { limit: 100 } ) ).items ) known.set( one.id , one );
		return [ ...known.values() ];
	};
	const listOf = ( page ) => allOf( ( cursor ) => host.client.doc( page , "docs.list" , { collection: "cards" , limit: 500 , ...cursor && { cursor } } ) );
	const docs = async () => {
		page = await host.client.page( "/blog" , me );
		// A doc from the other side of the mirror has an ID of its own here, and the same title.
		return new Set( ( await listOf( page ) ).map( ( { id , data } ) => data.title ?? id ) );
	};
	const acked = new Set();
	for ( let round = 0; round < MOST && ( round < ROUNDS || MOMENTS.some( ( name ) => !seen[ name ] ) ); round++ ) {
		// The first version of this round's site.
		const files = ( n ) => [ 0 , 1 , 2 , 3 , 4 , 5 ].map( ( at ) => ( { path: `p${at}.html` , text: `${n}-${round}-${"x".repeat( 3000 )}` } ) );
		const publish = async ( n ) => {
			const [ begun ] = await ask( { verb: "sites.begin" , input: { site: `s${round}` } } );
			const { update } = begun.result;
			const answers = await ask( { verb: "sites.put" , input: { update , items: files( n ) } } , { verb: "sites.finish" , input: { update } } );
			if ( answers.some( ( one ) => one.error ) ) throw new Error( JSON.stringify( answers ) );
		};
		await publish( "old" );
		const at = Date.now() + 400 + random( 1500 );
		await host.client.raw( page , "schedules.save" , { name: `s-${round}` , lambda: "lambdas/docs" , at: new Date( at ).toISOString() , collections: { cards: "change" } , input: { requests: [ add( `s-${round}` ) ] } } );
		let goesOn = true;
		const posting = ( async () => {
			for ( let n = 0; goesOn; n++ ) {
				const id = `w-${round}-${n}`;
				const answer = await new Promise( ( resolve ) => { const sent = request( hook , { method: "POST" , agent: false , headers: { Host: new URL( host.address ).host } } , ( got ) => { got.resume(); resolve( { status: got.statusCode } ); } ); sent.on( "error" , () => resolve( null ) ); sent.end( JSON.stringify( { steps: [ add( id ) ] } ) ); } );
				if ( answer?.status === 200 ) { acked.add( id ); seen.acked++; } else seen.unsure++;
				await pause( 60 );
			}
		})();
		const starting = ( async () => { for ( let n = 0; goesOn && n < 25; n++ ) { await host.client.raw( page , "lambdas.start" , { lambda: "lambdas/worker" , input: { steps: [ { sleep: n % 3 / 5 } ] } , callback: { lambda: "lambdas/echo" } } ).then( () => { started++; } , () => {} ); await pause( 40 ); } } )();
		const making = ( async () => { for ( let n = 0; goesOn && n < 6; n++ ) { const id = `p-${round}-${n}`; await host.client.doc( page , "docs.create" , { collection: "cards" , id , data: { title: id } } ).then( () => acked.add( id ) , () => {} ); await pause( 150 ); } } )();
		const mirroring = ( async () => { const there = await host.client.page( "/blog" , beside ); for ( let n = 0; goesOn && n < 8; n++ ) { const id = `m-${round}-${n}`; await host.client.doc( there , "docs.create" , { collection: "cards" , id , data: { title: id } } ).then( () => { acked.add( id ); seen.mirrored++; } , () => {} ); await pause( 110 ); } } )().catch( () => {} );
		let isFinished = false;
		const publishing = pause( random( 900 ) ).then( () => publish( "new" ) ).then( () => { isFinished = true; } , () => {} );
		await pause( 300 + random( 1900 ) );
		await host.kill();
		if ( Date.now() < at ) seen.missed++; else seen.early++;
		goesOn = false;
		await Promise.all( [ posting , making , mirroring , publishing , starting ] );
		await pause( random( 1500 ) );
		await host.relaunch();
		// Until nothing goes on any more.
		let quiet = 0;
		for ( let before = ""; quiet < 6; ) {
			await pause( 1000 );
			const all = await jobs();
			const now = `${all.length} ${all.filter( ( one ) => ![ "finished" , "failed" ].includes( one.state ) ).length}`;
			quiet = now === before && now.endsWith( " 0" ) && Date.now() > at + 1000 ? quiet + 1 : 0;
			before = now;
		}
		const all = await jobs();
		const there = await docs();
		const sides = [ page , await host.client.page( "/blog" , beside ) ];
		const both = await Promise.all( sides.map( async ( one ) => ( await listOf( one ) ).map( ( { data } ) => data.title ).sort().join( " " ) ) );
		if ( both[ 0 ] !== both[ 1 ] ) wrong.push( `round ${round}: the sides of the mirror have ${both.map( ( one ) => one.split( " " ).length ).join( " and " )} docs, not the same ones` );
		const listed = ( await paged() ).map( ( one ) => one.id );
		if ( new Set( listed ).size !== listed.length || listed.length < all.length ) wrong.push( `round ${round}: by pages the list has ${listed.length} jobs, ${new Set( listed ).size} of them different, and there are ${all.length}` );
		const count = ( name ) => all.filter( ( one ) => one.page === name ).length;
		if ( count( `s-${round}` ) !== 1 ) wrong.push( `round ${round}: the schedule has ${count( `s-${round}` )} jobs` );
		for ( const id of acked ) if ( !there.has( id ) ) { wrong.push( `round ${round}: ${id} is lost` ); acked.delete( id ); }
		const hooks = [ ...there ].filter( ( id ) => id.startsWith( "w-" ) ).length;
		if ( count( "shop" ) !== hooks ) wrong.push( `round ${round}: ${count( "shop" )} webhook jobs for ${hooks} docs` );
		if ( count( "watch" ) !== there.size ) wrong.push( `round ${round}: the trigger ran ${count( "watch" )} times for ${there.size} docs` );
		const everything = await paged();
		const workers = everything.filter( ( one ) => one.lambda === "test/lambdas/worker" );
		const backs = everything.filter( ( one ) => one.lambda === "test/lambdas/echo" && one.page !== "watch" );
		if ( workers.length < started ) wrong.push( `round ${round}: ${started - workers.length} jobs that were started are lost` );
		if ( workers.length !== backs.length ) wrong.push( `round ${round}: ${backs.length} callbacks for ${workers.length} jobs` );
		const minutes = everything.filter( ( one ) => one.page === "minutely" ).map( ( one ) => Math.floor( Date.parse( one.created_at ) / 60000 ) ).sort();
		const passed = Math.floor( Date.now() / 60000 ) - Math.floor( begun / 60000 );
		if ( new Set( minutes ).size !== minutes.length || Math.abs( minutes.length - passed ) > 1 ) wrong.push( `round ${round}: minutely ran at ${minutes} , ${passed} minutes passed` );
		const failed = all.filter( ( one ) => one.state === "failed" );
		if ( failed.length ) wrong.push( `round ${round}: failed ${JSON.stringify( failed[ 0 ] )}` );
		const live = path.join( host.folder , "data/sites/live" );
		const list = JSON.parse( await readFile( path.join( live , `s${round}.site.example.json` ) , "utf8" ) );
		const hashes = new Set( Object.values( list.files ).map( ( one ) => one.file ) );
		const got = await readFile( path.join( live , "files" , [ ...hashes ][ 0 ] ) , "utf8" );
		await Promise.all( [ ...hashes ].map( ( hash ) => access( path.join( live , "files" , hash ) ) ) );
		if ( hashes.size !== 1 || Object.keys( list.files ).length !== 6 ) wrong.push( `round ${round}: a half site` );
		if ( isFinished ) seen.finished++;
		if ( got.startsWith( "new" ) ) seen.sitesNew++; else { seen.sitesOld++; if ( isFinished ) wrong.push( `round ${round}: the site was finished and is the old one` ); }
		console.log( round , JSON.stringify( seen ) , "docs" , there.size , "jobs" , all.length , "wrong" , wrong.length );
	}
	for ( const name of MOMENTS ) if ( !seen[ name ] ) wrong.push( `the host was never stopped in this moment: ${name}` );
} catch ( error ) {
	wrong.push( String( error ) );
	console.log( error , host.log.split( "\n" ).slice( -15 ).join( "\n" ) );
} finally {
	console.log( wrong.length ? wrong.join( "\n" ) : "nothing wrong" );
	await host.stop();
}
process.exitCode = wrong.length > 0 ? 1 : 0;
