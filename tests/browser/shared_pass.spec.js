// The host says at an app's own address that other people use this computer, so that the browser there forgets
// what it knows. Then it gives an old doc.
import { expect , frameOf , signIn , test as base } from "./fixtures.js";
import { MAIN , TEST , TestHost } from "./host.js";

const test = base.extend( {
	named: async ( {} , use ) => {
		const host = await TestHost.start( { hasNames: true } );
		await use( host );
		await host.stop();
	},
	ignoreHTTPSErrors: true,
	proxy: async ( { named } , use ) => use( { server: named.tunnel.address } ),
	baseURL: MAIN,
});

test.slow();

const read = ( frame ) => frame.evaluate( () => host.docs.get( "cards" , "milk" ).then( ( { data } ) => data.title , ( { code } ) => code ) );
const known = ( page ) => page.evaluate( async () => ( { kinds: await Store.kinds() , isShared: Device.isShared } ) );

for ( const isLying of [ false , true ] ) test( `a session ends at an app's address, and the host calls the computer shared: ${isLying}` , async ( { page , named } ) => {
	await signIn( page , await named.link() );
	await page.goto( `${TEST}/` );
	let frame = await frameOf( page );
	await frame.evaluate( () => host.docs.create( "cards" , { title: "Old" } , { id: "milk" } ) );
	const old = await page.evaluate( () => Docs.ask( Page.current , "docs.get" , { collection: "cards" , ids: [ "milk" ] } ) );
	await frame.evaluate( () => host.docs.set( "cards" , "milk" , { title: "New" } ) );
	await page.reload();
	frame = await frameOf( page );
	expect( await read( frame ) ).toBe( "New" );
	await expect.poll( async () => ( await known( page ) ).kinds ).toContain( "places" );
	await page.addInitScript( ( [ isLying , old , address ] ) => {
		if ( window !== top ) return;
		addEventListener( "DOMContentLoaded" , () => {
			if ( typeof Transport !== "object" || location.origin !== address ) return;
			const { send } = Transport;
			Transport.send = async function( verb , ...rest ) {
				const answer = await send.call( this , verb , ...rest );
				return verb === "passes.use" && isLying ? { ...answer , shared: true } : answer;
			};
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				return verb === "docs.get" && input.ids?.includes( "milk" ) ? structuredClone( old ) : ask.call( this , page , verb , input , ...rest );
			};
		} , { once: true } );
	} , [ isLying , old , new URL( TEST ).origin ] );
	await page.context().clearCookies( { domain: new URL( TEST ).hostname } );
	await page.goto( `${TEST}/` );
	frame = await frameOf( page );
	const now = await known( page );
	expect( now.isShared ).toBe( false );
	expect( now.kinds ).toContain( "places" );
	expect( await read( frame ) ).toBe( "bad_doc" );
});

test( "on a computer that others use, an app's address keeps nothing either" , async ( { page , named } ) => {
	await page.goto( await named.link() );
	await page.locator( "#shared-sign-in" ).check();
	await page.locator( "#sign-in-button" ).click();
	await page.locator( ".shell-app" ).first().waitFor();
	await page.goto( `${TEST}/` );
	await frameOf( page );
	expect( await known( page ) ).toEqual( { kinds: [] , isShared: true } );
});
