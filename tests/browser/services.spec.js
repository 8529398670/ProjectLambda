// Accounts at other services: a page leads to the question of the host, the browser goes to the
// service and comes back, and a lambda gets a token.
import { expect , frameOf , test } from "./fixtures.js";

test.use( { isAlone: "services" , hasServices: true } );

const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );

// opened gives the page of the app, at a view of it.
async function opened( owner , path = "/test/deep/view" ) {
	if ( path ) await owner.goto( path );
	return frameOf( owner );
}

const given = ( frame ) => frame.evaluate( () => host.call( "lambdas/post" ) );
// The page goes away with this, so nobody waits for its answer.
const ask = ( frame , verb , service ) => frame.evaluate( ( [ verb , service ] ) => { host.services[ verb ]( service ); } , [ verb , service ] );
const state = ( frame , service ) => frame.evaluate( async ( name ) => ( await host.services.list() ).find( ( { service } ) => service === name ) , service );

async function connect( owner , answer ) {
	await ask( await opened( owner ) , "connect" , "mail" );
	await expect( body( owner ) ).toContainText( "wants to use your Example Mail." );
	await expect( body( owner ) ).toContainText( "api.mail.example.org" );
	await button( owner , "Go on to Example Mail" ).click();
	await owner.getByRole( "link" , { name: answer , exact: true } ).click();
}

test( "an account is connected, used and disconnected" , async ( { owner } ) => {
	let frame = await opened( owner );
	expect( await given( frame ) ).toEqual( { mail: "needs_connect" , letters: "needs_connect" } );
	expect( await state( frame , "mail" ) ).toMatchObject( { is_connected: false , name: "Example Mail" } );

	await connect( owner , "Nothing" );
	await expect( body( owner ) ).toContainText( "Example Mail is not connected, because it was not allowed there." );
	expect( new URL( owner.url() ).search ).toBe( "" );
	await button( owner , "Back to the app" ).click();
	await owner.waitForURL( "**/test/deep/view" );

	await connect( owner , "Less" );
	await expect( body( owner ) ).toContainText( "this was not allowed there" );
	await button( owner , "Back to the app" ).click();
	await owner.waitForURL( "**/test/deep/view" );
	frame = await opened( owner , "" );
	expect( ( await given( frame ) ).mail ).toBe( "needs_connect" );
	expect( ( await state( frame , "mail" ) ).missing ).toHaveLength( 1 );

	await connect( owner , "All" );
	await owner.waitForURL( "**/test/deep/view" );
	frame = await opened( owner , "" );
	expect( ( await given( frame ) ).mail ).toBe( "token-" );
	// Once it is, there is no question any more.
	expect( await frame.evaluate( () => host.services.connect( "mail" ) ) ).toBe( true );

	await owner.goto( "/_host/services" );
	await expect( body( owner ).locator( ".shell-row" ).filter( { hasText: "Example Mail" } ) ).toContainText( "Used by Test" );
	await expect( body( owner ).locator( "input[readonly]" ) ).toHaveValue( /\/_host\/connected$/ );

	await ask( await opened( owner ) , "disconnect" , "mail" );
	await expect( body( owner ) ).toContainText( "Should Test stop using your Example Mail?" );
	await button( owner , "Disconnect" ).click();
	await owner.waitForURL( "**/test/deep/view" );
	expect( ( await given( await opened( owner , "" ) ) ).mail ).toBe( "needs_connect" );

	// The host has it still, so the yes of the person is enough.
	await ask( await opened( owner ) , "connect" , "mail" );
	await button( owner , "Allow" ).click();
	await owner.waitForURL( "**/test/deep/view" );
	expect( ( await given( await opened( owner , "" ) ) ).mail ).toBe( "token-" );
});

test( "a key is typed in once and never shown" , async ( { owner } ) => {
	await ask( await opened( owner ) , "connect" , "letters" );
	await expect( body( owner ) ).toContainText( "needs a key of yours for it" );
	await expect( body( owner ).getByRole( "link" ) ).toHaveAttribute( "href" , "https://letters.example.org/keys" );
	await body( owner ).locator( "input[type=password]" ).fill( "my-very-own-key" );
	await body( owner ).locator( "input[type=number]" ).fill( "2" );
	await button( owner , "Save" ).click();
	await owner.waitForURL( "**/test/deep/view" );
	const frame = await opened( owner , "" );
	const all = [];
	for ( let at = 0; at < 3; at++ ) all.push( ( await given( frame ) ).letters );
	expect( all ).toEqual( [ "own my-ver" , "own my-ver" , "service_limit" ] );

	await owner.goto( "/_host/services" );
	const row = body( owner ).locator( ".shell-row" ).filter( { hasText: "Letters" } );
	await expect( row ).toContainText( "Your own key" );
	await row.getByRole( "button" , { name: "Change my key" } ).click();
	await expect( body( owner ).locator( "input[type=password]" ) ).toHaveValue( "" );
	await expect( body( owner ).locator( "input[type=number]" ) ).toHaveValue( "2" );
});

test( "nothing else gets through the return address" , async ( { owner } ) => {
	for ( const path of [ "/_host/connected" , "/_host/connected?state=other&code=x" ] ) {
		await owner.goto( path );
		await expect( body( owner ) ).toContainText( "This is over." );
		expect( new URL( owner.url() ).search ).toBe( "" );
	}
	await owner.goto( "/_host/services#connect=mail&account=other&app=other&view=https://evil.example" );
	await expect( body( owner ) ).toContainText( "This is over, or no app of yours uses this service any more." );
	const frame = await opened( owner );
	expect( await frame.evaluate( () => host.services.connect( "none" ).catch( ( { code } ) => code ) ) ).toBe( "not_listed" );
});
