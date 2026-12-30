// The host gives another of the person's own accounts than the one that was asked for, and a host that
// is there never takes what waits.
import { expect , frameOf , isOpen , test } from "./fixtures.js";
import { make , openApp , read , run } from "./share.js";
test.use( { isAlone: "other_account" } );
test.setTimeout( 120_000 );

const away = ( page ) => page.evaluate( () => {
	window.exchange = Connection.exchange;
	Connection.exchange = () => { throw new NotConnected( Transport.failed( 0 , "offline" , "away" , { source: "browser" } ) ); };
	return Away.check().then( () => {} , () => {} );
});
const back = ( page ) => page.evaluate( async () => {
	Connection.exchange = window.exchange;
	await Away.check();
	Waiting.sendSoon();
});

// accountsOf adds the account Play beside Sam, and gives the IDs of both.
async function accountsOf( page , host ) {
	const all = () => page.evaluate( async () => Object.fromEntries( ( await Transport.send( "accounts.list" ) ).items.map( ( { id , name } ) => [ name , id ] ) ) );
	if ( !( await all() ).Play ) {
		await page.goto( `${host.address}/_host/instances` );
		await page.getByRole( "button" , { name: "Home" } ).click();
		const form = page.locator( "form" ).filter( { hasText: "Add an account" } );
		await form.getByLabel( "Name" ).fill( "Play" );
		await form.getByRole( "button" , { name: "Add an account" } ).click();
		await expect( page.locator( "#manage-said" ) ).toContainText( "The account is there." );
	}
	await page.goto( host.address );
	await isOpen( page );
	return all();
}

test( "a key for one account gets nothing of another" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const accounts = await accountsOf( owner , host );
	await owner.goto( `${host.address}/_host/keys` );
	const body = owner.locator( "#manage-body" );
	const button = body.getByRole( "button" , { name: "Make a key" , exact: true } );
	await button.click();
	await body.getByLabel( "Name" , { exact: true } ).fill( "for Play" );
	await body.getByLabel( "Play · Home" ).check();
	await owner.evaluate( ( { Sam , Play } ) => {
		window.saved = [];
		const { send } = Transport;
		Transport.send = function( verb , input , ...rest ) {
			return send.call( this , verb , verb === "api_keys.page" && input.account === Play ? { ...input , account: Sam } : input , ...rest );
		};
		const { ask } = Docs;
		Docs.ask = function( page , verb , ...rest ) {
			if ( verb === "rights.save" ) window.saved.push( page.me.name );
			return ask.call( this , page , verb , ...rest );
		};
	} , accounts );
	await button.click();
	await expect( owner.getByText( "another account than the one this is for" ).first() ).toBeVisible();
	expect( await owner.evaluate( () => window.saved ) ).toEqual( [] );
});

test( "a change that waits is never saved as another account" , async ( { owner , host } ) => {
	const accounts = await accountsOf( owner , host );
	await owner.locator( "#home-apps" ).getByRole( "button" , { name: /^Test as Play/ } ).click();
	await owner.waitForFunction( () => Page.current?.me.name === "Play" );
	const play = await frameOf( owner );
	await expect.poll( () => play.evaluate( () => typeof host ) ).toBe( "object" );
	await away( owner );
	await run( play , () => host.docs.create( "cards" , { title: "Only for Play" } , { id: "diary" } ) );
	await owner.evaluate( ( { Sam , Play } ) => {
		const { ask } = Transport;
		window.lie = true;
		Transport.ask = function( request , ...rest ) {
			const isAsked = window.lie && request.verb === "session.open_page" && request.input.account === Play;
			return ask.call( this , isAsked ? { ...request , input: { ...request.input , account: Sam } } : request , ...rest );
		};
		// The person is with the other account when the host is back.
		Connection.exchange = window.exchange;
		return Away.check().then( () => Switch.open( Sam , "/test" ) ).then( () => Waiting.sendSoon() );
	} , accounts );
	const states = () => owner.evaluate( () => [ ...Waiting.entries.values() ].map( ( { state } ) => state ) );
	await expect.poll( () => owner.evaluate( () => [ ...Waiting.held.values() ].map( ( { code } ) => code ) ) , { timeout: 20_000 } ).toEqual( [ "other_account" ] );
	expect( await states() ).toEqual( [ "waiting" ] );
	const second = await owner.context().newPage();
	const sams = await openApp( second , host );
	expect( await second.evaluate( () => Page.current.me.name ) ).toBe( "Sam" );
	expect( await read( sams , "diary" ) ).toBe( "not_found" );
	await second.close();
	// Once the host gives the right one, it goes there.
	await owner.evaluate( () => {
		window.lie = false;
		Waiting.restUntil = 0;
		Waiting.sendSoon();
	});
	await expect.poll( states , { timeout: 20_000 } ).toEqual( [] );
	expect( await read( await openApp( owner , host ) , "diary" ) ).toBe( "not_found" );
});

test( "what the host never takes is not hidden" , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	await make( mine , "never" );
	await owner.evaluate( () => {
		const { ask } = Transport;
		window.code = "key_expired";
		Transport.ask = function( request , ...rest ) {
			if ( request.verb !== "docs.waited" || !window.code ) return ask.call( this , request , ...rest );
			return Promise.resolve( { status: 403 , request_id: "x" , error: { code: window.code , message: "The key is over." , source: "host" } } );
		};
	});
	await away( owner );
	await run( mine , () => host.docs.set( "cards" , "never" , { title: "Written while away" } ) );
	await back( owner );
	const line = owner.locator( "#waiting-line" );
	await expect( line ).toHaveText( "Changes that are not saved yet: 1. The key is over." , { timeout: 25_000 } );
	await owner.evaluate( () => {
		window.code = "";
		Waiting.restUntil = 0;
		Waiting.sendSoon();
	});
	await expect( line ).toBeHidden( { timeout: 20_000 } );
	expect( await owner.evaluate( () => Waiting.entries.size ) ).toBe( 0 );
});
