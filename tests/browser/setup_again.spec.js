// The host says that nothing was set up yet, to an owner whose browser knows a list.
import { another , expect , invite , isOpen , join , linkOf , signIn , test } from "./fixtures.js";
import { make , openApp } from "./share.js";
test.use( { isAlone: "setup_again" } );
test.setTimeout( 120_000 );
test( "a browser that knows the host does not set it up again without a question" , async ( { page , host } ) => {
	await signIn( page , await host.link() );
	await isOpen( page );
	for ( const id of [ "a" , "b" ] ) await make( await openApp( page , host ) , id );
	await page.evaluate( async () => { await Owner.open(); await Owner.renew( () => false , [] , true ); } );
	const known = () => page.evaluate( () => Firsts.of( "devices" , "owner" ) );
	const before = await known();
	await page.addInitScript( () => { if ( window === top ) addEventListener( "DOMContentLoaded" , () => {
		const { send } = Transport;
		Transport.send = async function( verb , ...rest ) {
			if ( verb === "setup.finish" ) return {};
			const answer = await send.call( this , verb , ...rest );
			return verb === "session.me" ? { ...answer , setup_done: false } : answer;
		};
	} , { once: true } ); } );
	await page.goto( host.address );
	await expect( page.locator( "#ask-heading" ) ).toContainText( "never set up" );
	await page.locator( "#ask-no" ).click();
	await expect( page.locator( "#screen-setup" ) ).toBeHidden();
	expect( await known() ).toEqual( before );
});

test( "a browser that knows the host does not start over without a question" , async ( { page , host } ) => {
	await signIn( page , await host.link() );
	await isOpen( page );
	const known = () => page.evaluate( () => Firsts.of( "devices" , "owner" ) );
	const before = await known();
	await page.addInitScript( () => { if ( window === top ) addEventListener( "DOMContentLoaded" , () => {
		const { send } = Transport;
		Transport.send = async function( verb , ...rest ) {
			if ( verb === "owner.save" ) window.isSaved = true;
			const answer = await send.call( this , verb , ...rest );
			return verb === "session.me" ? { ...answer , starts_over: { key_number: 1 , accounts: [] } } : answer;
		};
	} , { once: true } ); } );
	await page.goto( host.address );
	await expect( page.locator( "#ask-heading" ) ).toContainText( "start over" );
	await page.locator( "#ask-no" ).click();
	await expect( page.locator( "#screen-recovery" ) ).toBeHidden();
	expect( await page.evaluate( () => window.isSaved ?? false ) ).toBe( false );
	expect( await known() ).toEqual( before );
});

// Neither knows it under the owner's name: the list of a member is under their own, and on a shared computer
// only the session has one.
const screens = { over: "#screen-recovery" , again: "#screen-setup" };
const lie = async ( page , context , host , kind ) => {
	await context.addInitScript( ( kind ) => { if ( window === top ) addEventListener( "DOMContentLoaded" , () => {
		const { send } = Transport;
		Transport.send = async function( verb , ...rest ) {
			if ( verb === "owner.save" || verb === "setup.finish" ) return {};
			const answer = await send.call( this , verb , ...rest );
			if ( verb === "links.use" ) return { ...answer , owner_key: null };
			if ( verb !== "session.me" ) return answer;
			return { ...answer , ...kind === "over" ? { starts_over: { key_number: 1 , accounts: [] } } : { setup_done: false } };
		};
	} , { once: true } ); } , kind );
	await page.goto( host.address );
};

for ( const kind of [ "over" , "again" ] ) {
	test( `a member never gets the keys of the owner: ${kind}` , async ( { owner , browser , host } ) => {
		const link = await invite( owner , host );
		await another( browser , async ( page , context ) => {
			await join( page , link , "Alex" );
			expect( await page.evaluate( async () => ( await Device.read() ).list.person ) ).not.toBe( "owner" );
			await lie( page , context , host , kind );
			await expect( page.locator( "#problem" ) ).toContainText( "is not right" );
			await expect( page.locator( screens[ kind ] ) ).toBeHidden();
			await expect( page.locator( "#ask-heading" ) ).toBeHidden();
		});
	});

	// The new session has no list yet, and the host keeps the owner's key to itself.
	test( `a member who signed in anew is asked first: ${kind}` , async ( { owner , browser , host } ) => {
		const link = await invite( owner , host );
		await another( browser , async ( page , context ) => {
			await join( page , link , "Alex" );
			const again = await linkOf( page , host );
			await context.clearCookies();
			await lie( page , context , host , kind );
			await page.locator( "#screen-signed-out" ).waitFor();
			await page.goto( again );
			await page.locator( "#sign-in-button" ).click();
			await expect( page.locator( "#ask-heading" ) ).toContainText( kind === "over" ? "start over" : "never set up" );
			await page.locator( "#ask-no" ).click();
			await expect( page.locator( screens[ kind ] ) ).toBeHidden();
			expect( await page.evaluate( () => Firsts.of( "devices" , "owner" ) ) ).toBeNull();
		});
	});

	test( `an owner at a shared computer is asked first: ${kind}` , async ( { browser , host } ) => {
		await another( browser , async ( page , context ) => {
			await page.goto( await host.link() );
			await page.locator( "#screen-sign-in .shell-shared input" ).check();
			await page.locator( "#sign-in-button" ).click();
			await isOpen( page );
			await page.reload();
			await isOpen( page );
			await lie( page , context , host , kind );
			await expect( page.locator( "#ask-heading" ) ).toContainText( kind === "over" ? "start over" : "never set up" );
			await page.locator( "#ask-no" ).click();
			await expect( page.locator( screens[ kind ] ) ).toBeHidden();
		});
	});
}
