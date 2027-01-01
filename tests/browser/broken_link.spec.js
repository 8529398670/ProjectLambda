// A link for one app that is broken or made up, in a browser that somebody else used before.
import { expect , frameOf , isKept , isOpen , join , signIn , test as base } from "./fixtures.js";
import { settle } from "./share.js";
import { MAIN , TEST , TestHost } from "./host.js";

const test = base.extend( {
	named: async ( {} , use ) => {
		const host = await TestHost.start( { hasNames: true } );
		await use( host );
		await host.stop();
	},
	ignoreHTTPSErrors: true,
	launchOptions: [ async ( {} , use ) => use( { args: [ "--ignore-certificate-errors" ] } ) , { scope: "worker" } ],
	proxy: async ( { named } , use ) => use( { server: named.tunnel.address } ),
	baseURL: MAIN,
	home: async ( { page , named } , use ) => {
		await named.client.Owner.catchUp();
		await signIn( page , await named.link() );
		await use( page );
	},
});
test.setTimeout( 180_000 );

async function appLink( page ) {
	await page.goto( `${MAIN}/_host/account` );
	await page.locator( "#device-opens" ).selectOption( { label: "Only Test" } );
	await page.locator( "#device-button" ).click();
	await page.locator( "#device-qr" ).waitFor();
	return page.locator( "#device-link" ).inputValue();
}

const reports = ( page ) => page.evaluate( async () => {
	const { result , error } = await Docs.answer( Page.current , { verb: "docs.get" , input: { collection: "reports" , id: "sams" } } );
	return result?.data?.title ?? error?.code;
});

// What goes wrong in the browser of the first one, after the link was used.
function breaks( { kind , person } ) {
	addEventListener( "DOMContentLoaded" , () => {
		const { send , restart } = Transport;
		const open = SignIn.openAppKeys;
		let isUsed = false;
		Transport.send = async function( verb , ...rest ) {
			const answer = await send.call( this , verb , ...rest );
			if ( verb !== "links.use" ) return answer;
			isUsed = true;
			return kind === "the host gives others" ? { ...answer , app_keys: "A".repeat( answer.app_keys.length ) } : answer;
		};
		Transport.restart = async function( ...rest ) {
			if ( !isUsed || kind !== "the line breaks" ) return restart.apply( this , rest );
			isUsed = false;
			throw new HostError( 0 , { code: "offline" , message: "The line broke." , source: "browser" } );
		};
		SignIn.openAppKeys = function( ...rest ) {
			const keys = open.apply( this , rest );
			return kind === "it names the first one" ? { ...keys , list: { ...keys.list , person } } : keys;
		};
	} , { once: true } );
}

for ( const kind of [ "a wrong key" , "the host gives others" , "the line breaks" , "it names the first one" , "after a sign-out" ] ) test( `a link that brings no good keys shows nothing of who was here before: ${kind}` , async ( { home , browser , named } ) => {
	await settle( home , "reports" , "new_docs: {encryption: host-readable}" );
	const invited = await home.evaluate( async () => {
		const { items } = await Transport.send( "accounts.list" );
		return ( await Letting.invite( items[ 0 ].id , "user" , {} ) ).link;
	});
	const context = await browser.newContext( { ignoreHTTPSErrors: true , proxy: { server: named.tunnel.address } } );
	const other = await context.newPage();
	await join( other , invited , "Alex" );
	await isOpen( other );
	await home.goto( `${TEST}/` );
	const frame = await frameOf( home );
	await home.addLocatorHandler( home.locator( "#ask-yes" ) , ( button ) => button.click() );
	await frame.evaluate( () => host.call( "lambdas/docs" , { requests: [ { verb: "docs.create" , input: { collection: "reports" , id: "sams" , data: { title: "Report of Sam" } } } ] } ) );
	await home.goto( `${TEST}/reports` );
	await home.waitForFunction( () => Page.current?.app );
	expect( await reports( home ) ).toBe( "Report of Sam" );
	await isKept( home , "/reports" ).catch( async () => {
		await home.reload();
		await isKept( home , "/reports" );
		await home.waitForFunction( () => Page.current?.app );
	});
	const [ first , person ] = await home.evaluate( async () => [ Page.current.me.id , ( await Device.read() ).list.person ] );
	let link = await appLink( other );
	if ( kind === "after a sign-out" ) {
		const main = await home.context().newPage();
		await main.goto( `${MAIN}/_host/account` );
		await main.getByRole( "button" , { name: "Sign out" } ).click();
		await main.locator( "#screen-signed-out" ).waitFor();
		await main.close();
	} else await home.context().clearCookies( { domain: new URL( TEST ).hostname } );
	if ( [ "a wrong key" , "after a sign-out" ].includes( kind ) ) link = link.replace( /&key=.*$/ , `&key=${"A".repeat( 43 )}` );
	else await home.addInitScript( breaks , { kind , person } );
	await home.goto( link );
	// The first press in a window that did not have the focus does nothing there.
	await home.locator( "#sign-in-heading" ).click();
	await home.locator( "#sign-in-button" ).click();
	await expect.poll( () => home.evaluate( async () => ( await Device.read() )?.by ).catch( () => "on the way" ) ).toBe( "link" );
	await expect.poll( () => home.evaluate( () => SavedPages.find( "/reports" ).then( ( found ) => found !== null ) ).catch( () => true ) ).toBe( false );
	await home.context().setOffline( true );
	// The page can still be on its way to the app.
	await expect( () => home.goto( `${TEST}/reports` ) ).toPass();
	await home.waitForFunction( () => Page.current || document.getElementById( "main" ).innerText.trim() );
	expect( await home.evaluate( () => Page.current?.me?.id ?? null ) ).not.toBe( first );
	expect( await home.evaluate( () => Store.kinds().then( ( all ) => all.filter( ( one ) => one.endsWith( " seen" ) ).length ) ) ).toBe( 0 );
	await context.close();
});
