// The sealed connection, with someone in between who can read and change everything.
import { expect , frameOf , signIn , test } from "./fixtures.js";

const forged = ( envelope ) => ( {
	status: 200,
	headers: { "content-type": "application/json" },
	body: Buffer.from( JSON.stringify( { request_id: "0b8e7c9e-5a43-4a39-9f0c-0a4b6f1f2c11" , ...envelope } ) ),
} );
const forgedEnd = () => forged( { status: 401 , error: { code: "connection_ended" , message: "Ended." , source: "host" } } );

const turned = ( bytes , at ) => {
	const other = Buffer.from( bytes );
	other[ at < 0 ? other.length + at : at ] ^= 1;
	return other;
};

// openTest gives the test page's frame, which has a connection by then.
async function openTest( page ) {
	await page.goto( "/test" );
	return frameOf( page );
}

// once does something to the next message and leaves the rest alone.
function once( host , work ) {
	let left = true;
	host.tunnel.meddle = ( request , forward ) => {
		if ( request.path !== "/_host/sealed" || !left ) return forward();
		left = false;
		return work( request , forward );
	};
}

// create makes a card and gives "fine" or the code of what went wrong.
const create = ( frame , title ) => frame.evaluate( ( title ) => host.docs.create( "cards" , { title } ).then( ( { id } ) => id === "x" ? "forged" : "fine" , ( error ) => error.code ) , title );
// saved waits until the host has everything.
const saved = ( page ) => expect.poll( () => page.evaluate( () => Waiting.entries.size ) , { timeout: 20_000 } ).toBe( 0 );
const count = ( frame , title ) => frame.evaluate( ( title ) => host.docs.list( "cards" ).then( ( all ) => all.filter( ( doc ) => doc.data.title === title ).length ) , title );

test( "nobody on the way can read a thing" , async ( { page , host } ) => {
	const seen = [];
	host.tunnel.meddle = async ( { path , body } , forward ) => {
		const answer = await forward();
		seen.push( body , answer.body );
		if ( path === "/_host/key" ) seen.pop();
		return answer;
	};
	const link = await host.link();
	await signIn( page , link );
	const frame = await openTest( page );
	expect( await create( frame , "Private milk" ) ).toBe( "fine" );
	expect( await count( frame , "Private milk" ) ).toBe( 1 );
	const [ key , csrf ] = await page.evaluate( () => [ Page.current.key , Transport.csrf ] );
	host.tunnel.meddle = null;

	expect( seen.length ).toBeGreaterThan( 12 );
	const all = Buffer.concat( seen );
	const secret = new URLSearchParams( link.split( "#" )[ 1 ] ).get( "link" );
	// The name has its quotes, because three letters can come up in random bytes.
	for ( const text of [ secret , key , csrf , "Private milk" , "links.use" , "docs.create" , "connection.open" , "session" , "request_id" , "result" , '"Sam"' ] ) {
		if ( text ) expect( all.includes( text ) , text ).toBe( false );
	}
} );

test( "a changed request does nothing, and goes again" , async ( { owner , host } ) => {
	const frame = await openTest( owner );
	for ( const [ round , at ] of [ 3 , 20 , 24 , 30 , 60 , -1 ].entries() ) {
		const title = `Changed ${round}`;
		once( host , ( { body } , forward ) => forward( turned( body , at ) ) );
		expect( [ await create( frame , title ) , await count( frame , title ) ] , title ).toEqual( [ "fine" , 1 ] );
	}
} );

test( "a changed, forged or swapped answer is not believed" , async ( { owner , host } ) => {
	const frame = await openTest( owner );
	const own = forged( { status: 200 , result: { id: "x" , revision: 1 } } );
	const ways = [
		async ( request , forward ) => { const got = await forward(); return { ...got , body: turned( got.body , 30 ) }; },
		async ( request , forward ) => { await forward(); return own; },
		async ( request , forward ) => { await forward(); return forged( { status: 403 , error: { code: "not_allowed" , message: "No." , source: "host" } } ); },
		// The shell's own message comes back to it.
		async ( { body } , forward ) => { await forward(); return { ...own , body: body.subarray( 24 ) }; },
	];
	for ( const [ round , way ] of ways.entries() ) {
		once( host , way );
		// It asks again, and the change is still made once.
		expect( await create( frame , `Answer ${round}` ) ).toBe( "fine" );
		expect( await count( frame , `Answer ${round}` ) ).toBe( 1 );
	}

	// The same in place of a new connection, where nothing is sealed yet. A code that means
	// "send it again" would have the change done twice.
	for ( const code of [ "key_expired" , "changed" ] ) {
		let left = 1;
		host.tunnel.meddle = async ( { path } , forward ) => {
			if ( path === "/_host/sealed" && left > 0 ) { left--; await forward(); return forgedEnd(); }
			if ( path === "/_host/connect" ) return forged( { status: 401 , error: { code , message: "No." , source: "host" } } );
			return forward();
		};
		expect( await create( frame , `Connect ${code}` ) ).toBe( "fine" );
		host.tunnel.meddle = null;
		await saved( owner );
		expect( await count( frame , `Connect ${code}` ) ).toBe( 1 );
	}

	// Two answers at once, each for the other request.
	const both = [];
	host.tunnel.meddle = async ( request , forward ) => {
		const at = both.length;
		if ( at === 2 ) return forward();
		const got = await new Promise( ( resolve ) => {
			both.push( { resolve , got: forward() } );
			if ( both.length === 2 ) both.forEach( ( one , at ) => one.resolve( both[ 1 - at ].got ) );
		} );
		return got;
	};
	const swapped = [ create( frame , "Swapped a" ) , create( frame , "Swapped b" ) ];
	expect( await Promise.all( swapped ) ).toEqual( [ "fine" , "fine" ] );
	await saved( owner );
	expect( [ await count( frame , "Swapped a" ) , await count( frame , "Swapped b" ) ] ).toEqual( [ 1 , 1 ] );
	expect( await create( frame , "After that" ) ).toBe( "fine" );
} );

test( "a repeated or late request is done once" , async ( { owner , host } ) => {
	const frame = await openTest( owner );
	once( host , async ( request , forward ) => {
		const first = await forward();
		const again = await forward();
		expect( JSON.parse( again.body ).error.code ).toBe( "connection_ended" );
		return first;
	} );
	expect( await create( frame , "Repeated" ) ).toBe( "fine" );

	// Held back, while the shell is told that the connection ended.
	let late;
	once( host , ( request , forward ) => { late = forward; return forgedEnd(); } );
	expect( await create( frame , "Late" ) ).toBe( "fine" );
	expect( JSON.parse( ( await late() ).body ).error.code ).toBe( "connection_ended" );
	expect( [ await count( frame , "Repeated" ) , await count( frame , "Late" ) ] ).toEqual( [ 1 , 1 ] );
} );

test( "a change that was done is not done again after a forged end" , async ( { owner , host } ) => {
	const frame = await openTest( owner );
	once( host , async ( request , forward ) => { await forward(); return forgedEnd(); } );
	expect( [ await create( frame , "Done" ) , await count( frame , "Done" ) ] ).toEqual( [ "fine" , 1 ] );

	// The host has forgotten the connection, and the shell can still tell.
	once( host , async ( request , forward ) => {
		await forward();
		await host.halt();
		await host.launch();
		return forgedEnd();
	} );
	expect( await create( frame , "Before a restart" ) ).toBe( "fine" );
	await saved( owner );
	expect( await count( frame , "Before a restart" ) ).toBe( 1 );

	// One that only ever says this gets no further, and the change waits.
	let connects = 0;
	host.tunnel.meddle = ( { path } , forward ) => {
		if ( path === "/_host/connect" ) connects++;
		return path === "/_host/sealed" ? forgedEnd() : forward();
	};
	expect( await create( frame , "Never" ) ).toBe( "fine" );
	expect( await owner.evaluate( () => Waiting.entries.size ) ).toBe( 1 );
	expect( connects ).toBeLessThan( 20 );
	host.tunnel.meddle = null;
	await saved( owner );
	expect( await count( frame , "Never" ) ).toBe( 1 );
	expect( await create( frame , "Then" ) ).toBe( "fine" );
} );

test( "many changes and a restart in the middle" , async ( { owner , host } ) => {
	const frame = await openTest( owner );
	const all = frame.evaluate( async () => {
		const codes = [];
		// It goes on for a while after the host is back, however long that takes.
		for ( let round = 0 , left = 10; left > 0; round++ ) {
			if ( window.isBack ) left--;
			const made = Array.from( { length: 5 } , ( _ , at ) => host.docs.create( "cards" , { title: `Many ${round}.${at}` } ).then( () => "fine" , ( error ) => error.code ) );
			codes.push( ...await Promise.all( made ) );
			await new Promise( ( resolve ) => setTimeout( resolve , 20 ) );
		}
		return codes;
	} );
	await owner.waitForTimeout( 200 );
	await host.halt();
	await host.launch();
	await frame.evaluate( () => { window.isBack = true; } );
	const codes = await all;
	expect( codes.at( -1 ) ).toBe( "fine" );
	const titles = await frame.evaluate( () => host.docs.list( "cards" ).then( ( docs ) => docs.map( ( doc ) => doc.data.title ).filter( ( title ) => title?.startsWith( "Many " ) ) ) );
	expect( new Set( titles ).size ).toBe( titles.length );
	expect( titles.length ).toBeGreaterThanOrEqual( codes.filter( ( code ) => code === "fine" ).length );
} );

test( "another host is not trusted" , async ( { owner , host , browser } ) => {
	const other = await owner.evaluate( () => Array.from( Crypt.boxPair( Crypt.random( 32 ) ).publicKey ) );
	const paths = [];
	const meddle = async ( { path } , forward ) => {
		paths.push( path );
		const got = await forward();
		return path === "/_host/key" ? { ...got , body: Buffer.from( other ) } : got;
	};

	// Someone with a new link, who has never been here.
	const context = await browser.newContext( { baseURL: host.address } );
	const page = await context.newPage();
	const link = await host.link();
	host.tunnel.meddle = meddle;
	await page.goto( link );
	await expect( page.locator( "#problem" ) ).toContainText( "not the host that this browser knows" );
	expect( new Set( paths ) ).toEqual( new Set( [ "/_host/key" ] ) );
	// Someone without a link gives nothing away and cannot get far.
	await page.goto( "/" );
	await expect( page.locator( "#problem" ) ).not.toBeEmpty();
	await context.close();

	// Someone who is signed in has the right key already.
	paths.length = 0;
	await openTest( owner );
	expect( paths ).not.toContain( "/_host/key" );
} );

test( "a copied cookie opens nothing" , async ( { owner , browser , host } ) => {
	const context = await browser.newContext( { baseURL: host.address } );
	await context.addCookies( await owner.context().cookies() );
	const page = await context.newPage();
	for ( const path of [ "/" , "/test" ] ) {
		await page.goto( path );
		await expect( page.getByRole( "heading" , { name: "Sign in" , exact: true } ) ).toBeVisible();
	}
	const codes = await page.evaluate( async () => {
		const verbs = [ "session.me" , "apps.list" , "session.new_link" ];
		// Also if it says nothing about what it knows.
		Connection.current.trusted = true;
		return Promise.all( verbs.map( ( verb ) => Transport.ask( { verb } ).then( ( answer ) => answer.error?.code ) ) );
	} );
	expect( new Set( codes ) ).toEqual( new Set( [ "not_signed_in" ] ) );
	await context.close();
} );

test( "the keys of this browser cannot be read" , async ( { owner } ) => {
	const found = await owner.evaluate( async () => {
		const { signer , lock , sealed , host } = await Device.read();
		const tries = [ crypto.subtle.exportKey( "pkcs8" , signer ) , crypto.subtle.exportKey( "raw" , lock ) ];
		const results = await Promise.allSettled( tries );
		return [ signer.extractable , lock.extractable , sealed.length , host.length , results.map( ( { status } ) => status ) , Object.keys( localStorage ).filter( ( name ) => name !== "theme" ) ];
	} );
	// The colors of the last theme are the only thing that is kept in the open.
	expect( found ).toEqual( [ false , false , 48 , 1216 , [ "rejected" , "rejected" ] , [] ] );
	await owner.goto( "/_host/account" );
	await owner.getByRole( "button" , { name: "Sign out" } ).click();
	await expect( owner.getByRole( "heading" , { name: "Sign in" , exact: true } ) ).toBeVisible();
	expect( await owner.evaluate( () => Device.read().then( ( saved ) => saved === undefined ) ) ).toBe( true );
} );

test( "names of browsers" , async ( { page } ) => {
	await page.goto( "/" );
	await page.waitForFunction( () => typeof Device === "object" && Text.get( "device.unknown" ) );
	const mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
	const windows = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
	const agents = [
		[ "Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Mobile/15E148 Safari/604.1" , 5 ],
		[ mac , 0 ],
		[ mac , 5 ],
		[ windows , 0 ],
		[ `${windows} Edg/140.0.0.0` , 0 ],
		[ "Mozilla/5.0 (X11; Linux x86_64; rv:143.0) Gecko/20100101 Firefox/143.0" , 0 ],
		[ "curl/8" , 0 ],
	];
	const names = await page.evaluate( ( agents ) => agents.map( ( [ agent , touches ] ) => Device.name( agent , touches ) ) , agents );
	expect( names ).toEqual( [ "Safari on iPhone" , "Safari on Mac" , "Safari on iPad" , "Chrome on Windows" , "Edge on Windows" , "Firefox on Linux" , "Unknown browser" ] );
} );
