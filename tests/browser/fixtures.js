import { test as base } from "@playwright/test";
import { OtherSite , TestHost } from "./host.js";

export { expect } from "@playwright/test";

export const test = base.extend( {
	host: [ async ( {} , use ) => {
		const host = await TestHost.start();
		await use( host );
		await host.stop();
	} , { scope: "worker" , timeout: 60_000 } ],

	other: async ( {} , use ) => {
		const site = await OtherSite.start();
		await use( site );
		await site.stop();
	},

	baseURL: async ( { host } , use ) => use( host.address ),

	// owner is a page whose browser is signed in.
	owner: async ( { page , host } , use ) => {
		const [ name , value ] = ( await host.useLink() ).split( "=" );
		await page.context().addCookies( [ { name , value , url: host.address , httpOnly: true , sameSite: "Lax" } ] );
		await use( page );
	},
} );

// frameOf waits for the page in the frame and gives its frame.
export async function frameOf( page ) {
	await page.frameLocator( "#frame-place iframe" ).locator( "html[data-started]" ).waitFor();
	return page.frames().find( ( frame ) => frame.parentFrame() === page.mainFrame() );
}

// callsOf collects every call to the host from now on.
export function callsOf( page ) {
	const calls = [];
	page.on( "request" , ( request ) => {
		if ( request.url().endsWith( "/_host/api" ) ) calls.push( request.postDataJSON() );
	} );
	return calls;
}

// openBoard starts with these cards and no others. The board itself is never
// deleted, because the ID of a deleted doc cannot be used again.
export async function openBoard( page , cards = [] , view = "" ) {
	await page.goto( "/todo" );
	let frame = await frameOf( page );
	const ids = await frame.evaluate( async ( cards ) => {
		for ( const { id } of await host.docs.list( "cards" ) ) await host.docs.delete( "cards" , id );
		const ids = [];
		for ( const card of cards ) {
			const made = await host.docs.create( "cards" , { note: "" , list: "todo" , done: false , order: ( ids.length + 1 ) * 1024 , ...card } );
			ids.push( made.id );
		}
		return ids;
	} , cards );
	await page.goto( "/todo" + view.replace( "ID" , ids[ 0 ] ) );
	frame = await frameOf( page );
	return { frame , ids };
}
