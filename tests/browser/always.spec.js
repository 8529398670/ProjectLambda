// Lambdas that stay: how an admin switches one on, how a page talks to it, and what the screen says
// when it breaks.
import path from "node:path";
import { expect , frameOf , signIn , test } from "./fixtures.js";
import { TestHost } from "./host.js";

const folder = path.join( import.meta.dirname , "../always" );

test( "a lambda stays, and a page talks to it" , async ( { browser } ) => {
	// A new version is tried for half a minute before it is live.
	test.setTimeout( 240_000 );
	const host = await TestHost.start( { isReadable: true , more: { name: "always" , folder , apps: [ path.join( folder , "app.yaml" ) ] , pages: [ "/orders" ] } } );
	const context = await browser.newContext( { baseURL: host.address } );
	try {
		const page = await context.newPage();
		await signIn( page , await host.link() );
		const body = page.locator( "#manage-body" );
		const stay = body.locator( "div.shell-row" , { has: page.getByText( "always/lambdas/stay" , { exact: true } ) } );
		const press = ( name ) => stay.getByRole( "button" , { name , exact: true } ).click();
		await page.goto( "/_host/jobs" );
		await expect( stay ).toContainText( "Off" );
		await expect( body ).toContainText( "On this host 5 can be on" );
		await press( "Switch on" );
		await expect( body.getByLabel( "a" , { exact: true } ) ).toHaveValue( "change" );
		await body.getByRole( "button" , { name: "Switch on" , exact: true } ).click();
		await expect( stay ).toContainText( "Running" , { timeout: 20_000 } );
		await expect( stay ).toContainText( "On for Sam" );
		await expect( stay ).toContainText( "a: " );

		await page.goto( "/orders" );
		const frame = await frameOf( page );
		const found = ( id ) => frame.evaluate( ( id ) => host.docs.get( "a" , id ).then( ( doc ) => doc.data ?? doc , () => null ) , id );
		const order = ( id , order ) => frame.evaluate( ( [ id , order ] ) => host.docs.create( "a" , { order } , { id: `do-${id}` } ) , [ id , order ] );
		await frame.evaluate( () => host.docs.create( "a" , { order: "none" } , { id: "room" } ) );
		// It hears of what changes from the moment it watches, and says when that is.
		await expect.poll( () => frame.evaluate( () => host.docs.list( "a" ).then( ( all ) => all.some( ( { id } ) => id.startsWith( "start-" ) ) ) ) , { timeout: 20_000 } ).toBe( true );
		await order( "1" , "listen" );
		await expect.poll( () => found( "did-1" ) ).toMatchObject( { count: 1 } );
		// It begins to listen a moment later, and what was said before is gone.
		await expect.poll( async () => {
			await frame.evaluate( async () => {
				window.room ??= host.channel( { collection: "a" , id: "room" } );
				await window.room.send( "say" , "hello" );
			});
			return found( "heard-hello" );
		}).toMatchObject( { doc: "room" } );

		await order( "2" , "end" );
		await page.goto( "/_host/jobs" );
		await expect( stay ).toContainText( "Running" , { timeout: 20_000 } );
		await press( "Switch off" );
		await expect( page.locator( "#manage-said" ) ).toContainText( "It is off" );
		await expect( stay ).toContainText( "Off" , { timeout: 20_000 } );
		await expect( stay.getByRole( "button" , { name: "Switch off" } ) ).toHaveCount( 0 );
	} finally {
		await context.close();
		await host.stop();
	}
});
