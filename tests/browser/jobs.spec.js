// Jobs: what a page sees of them as it happens, and what is left when something breaks.
import { another , expect , frameOf , signIn , test } from "./fixtures.js";

async function openTest( page , address = "" ) {
	await page.goto( `${address}/test` );
	return frameOf( page );
}

test.afterEach( ( { host } ) => { host.tunnel.stream = null; } );

let made = 0;
const newId = () => `job-${process.pid}-${Date.now()}-${++made}`;

const send = ( verb , input ) => ( { verb , input } );
const chunks = ( from , to , pause = 0.05 ) => Array.from( { length: to - from } , ( _ , at ) => [ send( "run.send" , { chunk: from + at } ) , { sleep: pause } ] ).flat();

const start = ( frame , steps , options ) => frame.evaluate( ( [ steps , options ] ) => host.start( "lambdas/worker" , { steps } , options ) , [ steps , options ] );
const result = ( frame , id ) => frame.evaluate( ( id ) => host.result( id ).catch( ( { code , status , message , source } ) => ( { code , status , message , source } ) ) , id );

// follow gives the events of a job until its end, without their places.
const follow = ( frame , id ) => frame.evaluate( async ( id ) => {
	const events = [];
	for await ( const { at , time , ...event } of host.follow( id ) ) events.push( event );
	return events;
} , id );
const chunksOf = ( events ) => events.filter( ( { kind } ) => kind === "chunk" ).map( ( { chunk } ) => chunk );

test( "a page follows a job from its start to its end" , async ( { owner } ) => {
	const frame = await openTest( owner );
	const id = await start( frame , [ { say: "hello" } , send( "run.progress" , { done: 0.5 , text: "Half" } ) , ...chunks( 0 , 3 ) ] , { about: [ { collection: "cards" , id: "one" } ] } );
	const events = await follow( frame , id );
	expect( events[ 0 ] ).toEqual( { kind: "state" , state: "waiting" , try: 0 } );
	expect( events.slice( 1 ) ).toEqual( [
		{ kind: "state" , state: "running" , try: 1 },
		{ kind: "line" , level: "output" , text: "hello" },
		{ kind: "progress" , done: 0.5 , text: "Half" },
		{ kind: "chunk" , chunk: 0 },
		{ kind: "chunk" , chunk: 1 },
		{ kind: "chunk" , chunk: 2 },
		{ kind: "state" , state: "finished" , try: 1 },
	] );
	// Whoever comes later gets all of it too.
	expect( await follow( frame , id ) ).toEqual( events );
	expect( ( await result( frame , id ) ).job ).toEqual( { id , try: 1 , note: null } );
	const seen = await frame.evaluate( async ( id ) => ( { job: await host.job( id ) , jobs: await host.jobs( { doc: { collection: "cards" , id: "one" } } ) , lines: await host.jobLog( id ) } ) , id );
	expect( seen.job ).toMatchObject( { id , state: "finished" , progress: { done: 0.5 , text: "Half" } , lambda: "test/lambdas/worker" } );
	expect( seen.jobs.items.map( ( { id } ) => id ) ).toEqual( [ id ] );
	expect( seen.lines.map( ( { text } ) => text ) ).toEqual( [ "hello" ] );

	// All in one, and an error of the lambda.
	const streamed = await frame.evaluate( async ( steps ) => {
		const found = [];
		for await ( const event of host.stream( "lambdas/worker" , { steps } ) ) if ( event.kind === "chunk" ) found.push( event.chunk );
		return found;
	} , chunks( 5 , 8 ) );
	expect( streamed ).toEqual( [ 5 , 6 , 7 ] );
	expect( await result( frame , await start( frame , [ { fail: "no_milk" } ] ) ) ).toEqual( { code: "no_milk" , status: 418 , message: "It did not work." , source: "lambda" } );
	expect( ( await frame.evaluate( () => host.job( "x" ).catch( ( error ) => error.code ) ) ) ).toBe( "no_job" );
} );

test( "a page cancels a job, and stops to follow one" , async ( { owner } ) => {
	const frame = await openTest( owner );
	const id = await start( frame , [ ...chunks( 0 , 1 ) , { until_cancelled: true } ] );
	const states = await frame.evaluate( async ( id ) => {
		const states = [];
		for await ( const event of host.follow( id ) ) {
			if ( event.kind === "chunk" ) await host.cancel( id );
			if ( event.state ) states.push( event.state );
		}
		return states;
	} , id );
	expect( states ).toEqual( [ "waiting" , "running" , "cancelled" ] );
	expect( ( await result( frame , id ) ).code ).toBe( "cancelled" );

	const other = await start( frame , [ ...chunks( 0 , 1 ) , { until_cancelled: true } ] );
	await frame.evaluate( async ( id ) => { for await ( const event of host.follow( id ) ) if ( event.kind === "chunk" ) break; } , other );
	await owner.waitForFunction( () => Jobs.open === 0 );
	expect( ( await frame.evaluate( ( id ) => host.job( id ) , other ) ).state ).toBe( "running" );
	// It goes on when the page is closed.
	await owner.goto( "/" );
	const again = await openTest( owner );
	expect( ( await again.evaluate( ( id ) => host.job( id ) , other ) ).state ).toBe( "running" );
	await again.evaluate( ( id ) => host.cancel( id ) , other );
	await follow( again , other );
} );

test( "nothing is lost or comes twice, whatever is done to a stream" , async ( { owner , host } ) => {
	const frame = await openTest( owner );
	let old = null;
	const breaks = {
		"it breaks after two": async function* ( events ) { let n = 0; for await ( const event of events ) { old = event; if ( n++ === 2 ) return; yield event; } },
		"one is left out": async function* ( events ) { let n = 0; for await ( const event of events ) if ( n++ !== 3 ) yield event; },
		"each comes twice": async function* ( events ) { for await ( const event of events ) yield* [ event , event ]; },
		"two change places": async function* ( events ) {
			let kept = null;
			let n = 0;
			for await ( const event of events ) {
				if ( n++ === 2 ) { kept = event; continue; }
				yield event;
				if ( kept ) yield kept;
				kept = null;
			}
		},
		"one is changed": async function* ( events ) { let n = 0; for await ( const event of events ) yield n++ === 3 ? event.replace( /.(.{8})$/ , ( _ , end ) => `${_[ 0 ] === "A" ? "B" : "A"}${end}` ) : event; },
		"one of another stream": async function* ( events ) { let n = 0; for await ( const event of events ) { if ( n++ === 3 ) yield old; yield event; } },
		"it is no stream": async function* () { yield "<html>Bad gateway</html>"; },
	};
	const all = Array.from( { length: 30 } , ( _ , at ) => at );
	const ids = [];
	for ( const [ name , change ] of Object.entries( breaks ) ) {
		const id = await start( frame , chunks( 0 , 30 , 0.02 ) );
		ids.push( id );
		// The first streams are broken, and then the line is good again.
		const first = host.tunnel.streams;
		host.tunnel.stream = ( events , number ) => number <= first + 2 ? change( events ) : events;
		const events = await follow( frame , id );
		expect( chunksOf( events ) , name ).toEqual( all );
		expect( events.filter( ( { state } ) => state ).map( ( { state } ) => state ) , name ).toEqual( [ "waiting" , "running" , "finished" ] );
		expect( host.tunnel.streams - first , name ).toBeGreaterThan( 1 );
	}
	// What the tunnel sees says nothing.
	const seen = [];
	host.tunnel.stream = async function* ( events ) { for await ( const event of events ) { seen.push( event ); yield event; } };
	await follow( frame , ids[ 0 ] );
	expect( seen.length ).toBeGreaterThan( 30 );
	expect( seen.every( ( event ) => /^(data: [A-Za-z0-9+/]+=*|:)$/.test( event ) ) ).toBe( true );
} );

test( "a private job" , async ( { owner , browser , host } ) => {
	const id = newId();
	const frame = await openTest( owner );
	await frame.evaluate( ( id ) => host.docs.create( "cards" , { title: "Milk" } , { id } ) , id );
	const docs = [ { collection: "cards" , ids: [ id ] , change: true } ];
	const steps = [ { say: "said" } , send( "docs.get" , { collection: "cards" , id } ) , send( "docs.set" , { collection: "cards" , id , fields: { by: "job" } } ) ];
	const job = await start( frame , steps , { docs } );
	const events = await follow( frame , job );
	expect( events.map( ( { text , state } ) => text ?? state ) ).toEqual( [ "waiting" , "running" , "said" , "finished" ] );
	const { answers } = await result( frame , job );
	expect( answers[ 0 ].result.data ).toEqual( { title: "Milk" } );
	expect( ( await frame.evaluate( ( id ) => host.docs.get( "cards" , id ) , id ) ).data ).toEqual( { title: "Milk" , by: "job" } );
	// It is found by its doc, and says what the host may know.
	const { items } = await frame.evaluate( ( id ) => host.jobs( { doc: { collection: "cards" , id } } ) , id );
	expect( items ).toMatchObject( [ { id: job , is_private: true , state: "finished" } ] );
	const failed = await start( frame , [ { fail: "sour_milk" } ] , { docs } );
	expect( await result( frame , failed ) ).toMatchObject( { code: "sour_milk" , status: 418 } );
	expect( ( await frame.evaluate( ( id ) => host.job( id ) , failed ) ).code ).toBe( "lambda_error" );

	// The host itself has only what is sealed, and another browser of the account opens it.
	const given = await owner.evaluate( ( id ) => Page.send( Page.current , { verb: "lambdas.result" , input: { id } } ) , job );
	expect( Object.keys( given.result ).sort() ).toEqual( [ "key_number" , "sealed" ] );
	await another( browser , async ( page ) => {
		await signIn( page , await host.link() );
		expect( ( await result( await openTest( page , host.address ) , job ) ).answers[ 0 ].result.data ).toEqual( { title: "Milk" } );
	} );
	// The one of another job does not pass for it.
	const swapped = await owner.evaluate( async ( [ job , failed ] ) => {
		const send = Page.send;
		Page.send = ( page , request ) => send.call( Page , page , { ...request , input: { id: failed } } );
		try { return await Jobs.result( Page.current , { verb: "lambdas.result" , input: { id: job } } ); } finally { Page.send = send; }
	} , [ job , failed ] );
	expect( swapped.error.code ).toBe( "bad_result" );
	// Nor does one that the host made up in the open.
	const open = await owner.evaluate( async ( job ) => {
		const send = Page.send;
		Page.send = async () => ( { status: 200 , result: { value: "made up" } } );
		try { return await Jobs.result( Page.current , { verb: "lambdas.result" , input: { id: job } } ); } finally { Page.send = send; }
	} , job );
	expect( open.error.code ).toBe( "bad_result" );
} );

test( "jobs after a stop and after a power cut" , async ( { owner , host } ) => {
	test.setTimeout( 90_000 );
	const id = newId();
	const frame = await openTest( owner );
	await frame.evaluate( ( id ) => host.docs.create( "cards" , {} , { id } ) , id );
	const wait = [ send( "run.save" , { note: "far" } ) , ...chunks( 0 , 1 ) , { until_cancelled: true } ];
	const [ open , closed ] = [ await start( frame , wait ) , await start( frame , wait , { docs: [ { collection: "cards" , ids: [ id ] } ] } ) ];
	// The page hears of both all the time.
	const heard = frame.evaluate( ( ids ) => Promise.all( ids.map( async ( id ) => {
		const states = [];
		for await ( const event of host.follow( id ) ) {
			if ( event.state ) states.push( `${event.state} ${event.try}` );
			if ( event.kind === "chunk" && states.at( -1 ) === "running 3" ) await host.cancel( id );
		}
		return states;
	} ) ) , [ open , closed ] );
	const running = async ( id , tries ) => expect.poll( async () => {
		const { state , try: tried } = await frame.evaluate( ( id ) => host.job( id ) , id ).catch( () => ( {} ) );
		return `${state} ${tried}`;
	} , { timeout: 30_000 } ).toBe( `running ${tries}` );
	await running( open , 1 );
	await running( closed , 1 );
	// Each of them has saved its note by now.
	await expect.poll( () => owner.evaluate( () => Jobs.open ) ).toBe( 2 );
	await owner.waitForTimeout( 500 );
	await host.halt( { isPatient: true } );
	await host.relaunch();
	await running( open , 2 );
	expect( await result( frame , closed ) ).toMatchObject( { code: "keys_lost" , source: "host" } );
	await host.kill();
	await host.relaunch();
	const [ first , second ] = await heard;
	expect( [ first[ 0 ] , first.at( -1 ) ] ).toEqual( [ "waiting 0" , "cancelled 3" ] );
	expect( second.at( -1 ) ).toMatch( /^failed/ );
} );

test( "many open streams are in nobody's way" , async ( { owner , host } ) => {
	const { client } = host;
	const page = await client.page( "/test" );
	const input = { lambda: "lambdas/worker" , input: { steps: [ { until_cancelled: true } ] } };
	const { job } = await client.answer( page , { verb: "lambdas.start" , input } );
	const stop = new AbortController();
	// Those that heard something. How much that is depends on how soon the job begins.
	const answered = new Set();
	// More than one browser can have, so that some are told to wait.
	const open = Array.from( { length: 30 } , ( _ , at ) => client.Connection.stream( { verb: "lambdas.follow" , input: { id: job } , key: page.key } , () => answered.add( at ) , stop.signal ) );
	await expect.poll( () => answered.size ).toBe( 12 );
	const refused = await Promise.race( open );
	expect( refused.error ).toMatchObject( { code: "too_many_requests" , source: "host" } );
	const started = Date.now();
	const frame = await openTest( owner );
	await frame.evaluate( () => host.docs.list( "cards" ) );
	expect( Date.now() - started ).toBeLessThan( 5000 );
	stop.abort();
	await Promise.all( open );
	await client.answer( page , { verb: "lambdas.cancel" , input: { id: job } } );
} );
