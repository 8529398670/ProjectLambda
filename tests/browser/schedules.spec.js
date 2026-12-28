// Schedules and webhooks: what a page and a lambda's end can set off, and the screens for them.
import { expect , frameOf , test } from "./fixtures.js";

const body = ( page ) => page.locator( "#manage-body" );
// A job of a schedule has its name too, but in another card.
const rowOf = ( page , name ) => body( page ).locator( ".card" ).first().locator( ".shell-row" , { hasText: name } );

const runs = ( frame , label ) => frame.evaluate( async ( label ) => {
	const { items } = await host.schedules.list();
	return items.find( ( { name } ) => name === label )?.job ?? null;
} , label );

test( "a page has a lambda run when something changes" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await frame.evaluate( () => host.docs.create( "cards" , { title: "Party" } , { id: "party-of-schedules" } ) );
	const box = await frame.evaluate( () => host.boxes.make( "cards" , "party-of-schedules" , { most: 3 } ) );
	const made = await frame.evaluate( () => host.schedules.save( { name: "watch" , lambda: "lambdas/echo" , changes: "cards" , input: { mine: true } } ) );
	expect( made ).toMatchObject( { name: "watch" , changes: "cards" , paused: null , job: null } );
	await frame.evaluate( () => host.docs.create( "cards" , { title: "Milk" } , { id: "milk-of-schedules" } ) );
	await expect.poll( () => runs( frame , "watch" ) , { timeout: 20_000 } ).not.toBe( null );
	const first = await runs( frame , "watch" );
	expect( await frame.evaluate( ( id ) => host.result( id ) , first ) ).toMatchObject( { input: { mine: true , what: "made" , doc: expect.any( String ) } } );

	// What comes into a drop box counts too.
	await frame.evaluate( ( box ) => host.entries.add( { from: "me" } , { collection: "cards" , doc: "party-of-schedules" , box } ) , box );
	await expect.poll( () => runs( frame , "watch" ) , { timeout: 20_000 } ).not.toBe( first );
	expect( await frame.evaluate( async ( id ) => host.result( id ) , await runs( frame , "watch" ) ) ).toMatchObject( { input: { what: "entry" , box } } );

	// Taking it back is a step like any other.
	await frame.evaluate( ( id ) => host.schedules.delete( id ) , made.id );
	expect( await frame.evaluate( () => host.schedules.list().then( ( { items } ) => items.length ) ) ).toBe( 0 );
	await frame.evaluate( () => host.undo() );
	// The page does not listen for changes, so it is opened anew.
	const again = async ( work , input ) => ( await frameOf( owner ) ).evaluate( work , input );
	await expect.poll( () => again( () => host.schedules.list().then( ( { items } ) => items.map( ( { name } ) => name ) ) ).catch( () => [] ) ).toEqual( [ "watch" ] );
	await again( ( id ) => host.schedules.delete( id ) , made.id );
});

test( "one lambda after the other" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	const id = await frame.evaluate( () => host.start( "lambdas/echo" , { first: 1 } , { callback: { lambda: "lambdas/worker" } } ) );
	const next = () => frame.evaluate( async ( id ) => {
		const { items } = await host.jobs();
		const [ found ] = items;
		return found.id !== id && found.lambda.endsWith( "/worker" ) && found.state;
	} , id );
	await expect.poll( next , { timeout: 20_000 } ).toBe( "finished" );
});

test( "somebody makes a schedule on the screen" , async ( { owner } ) => {
	await owner.goto( "/_host/jobs" );
	await body( owner ).getByRole( "button" , { name: "Add a schedule" } ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "Each week" );
	await body( owner ).getByLabel( "App" , { exact: true } ).selectOption( { label: "Test" } );
	await body( owner ).getByLabel( "What runs" ).selectOption( "test/lambdas/echo" );
	await body( owner ).getByLabel( "When" , { exact: true } ).selectOption( "week" );
	await body( owner ).getByLabel( "Day" , { exact: true } ).selectOption( "5" );
	await body( owner ).getByLabel( "Time" , { exact: true } ).fill( "17:30" );
	await expect( body( owner ).getByRole( "status" ) ).toContainText( "Next:" );
	await body( owner ).getByRole( "button" , { name: "Save" } ).click();
	const row = rowOf( owner , "Each week" );
	await expect( row ).toContainText( "Every Friday at 17:30" );
	await row.getByRole( "button" , { name: "Pause" } ).click();
	await expect( row ).toContainText( "Paused" );
	await row.getByRole( "button" , { name: "Go on" } ).click();
	await expect( row ).not.toContainText( "Paused" );
	await row.getByRole( "button" , { name: "Run now" } ).click();
	await expect( row ).toContainText( "Last run" );

	// The form has what was chosen, and another way to say when.
	await row.getByRole( "button" , { name: "Change" } ).click();
	await expect( body( owner ).getByLabel( "Time" , { exact: true } ) ).toHaveValue( "17:30" );
	await body( owner ).getByLabel( "When" , { exact: true } ).selectOption( "cron" );
	await body( owner ).getByLabel( "Cron" ).fill( "99 * * * *" );
	await body( owner ).getByRole( "button" , { name: "Save" } ).click();
	await expect( owner.locator( "#error" ).or( body( owner ) ) ).toContainText( /minute/i );
	await body( owner ).getByLabel( "Cron" ).fill( "*/20 * * * *" );
	await body( owner ).getByRole( "button" , { name: "Save" } ).click();
	await expect( row ).toContainText( "*/20 * * * *" );
	// An admin sees it among those of the instance.
	await owner.goto( "/_host/people" );
	await body( owner ).getByRole( "button" , { name: "Show schedules" } ).click();
	await expect( rowOf( owner , "Each week" ) ).toBeVisible();
	await owner.goto( "/_host/jobs" );
	await row.getByRole( "button" , { name: "Delete" } ).click();
	await row.getByRole( "button" , { name: "Press again" } ).click();
	await expect( row ).toHaveCount( 0 );
});

test( "a webhook of an instance" , async ( { owner } ) => {
	await owner.goto( "/_host/people" );
	await body( owner ).getByRole( "button" , { name: "Add a webhook" } ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "at-home" );
	await body( owner ).getByLabel( "Address" ).fill( "https://127.0.0.1/hook" );
	await body( owner ).getByRole( "button" , { name: "Save" } ).click();
	await expect( body( owner ).getByLabel( "Secret" ) ).toHaveValue( /^whsec_/ );
	await owner.goto( "/_host/people" );
	const row = body( owner ).locator( ".shell-row" , { hasText: "at-home" } );
	await row.getByRole( "button" , { name: "Test" } ).click();
	await expect( row ).toContainText( "private address" );
});
