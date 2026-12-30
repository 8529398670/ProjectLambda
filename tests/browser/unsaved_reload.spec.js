// What is typed and not saved yet, when the shell loads the page of the app again.
import { expect , frameOf , test } from "./fixtures.js";
import { make , openApp , read , run , settle } from "./share.js";
test.use( { isAlone: "unsaved_reload" } );
test.setTimeout( 90_000 );
const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );
// As the skill says: unsaved while it is typed, and saved when the host says that the person leaves.
const type = ( frame , id ) => frame.evaluate( ( id ) => {
	globalThis.isOldPage = true;
	host.unsaved( true );
	host.on( "leave" , async () => {
		await host.docs.set( "cards" , id , { title: "Typed" } );
		host.unsaved( false );
	});
} , id );
const isNew = ( owner ) => expect.poll( async () => { try { return await ( await frameOf( owner ) ).evaluate( () => !globalThis.isOldPage ); } catch { return false; } } , { timeout: 15_000 } ).toBe( true );
const asked = ( page ) => page.locator( "#ask-yes" ).isVisible();

test( "control: Home saves it" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	await make( frame , "home" );
	await type( frame , "home" );
	await owner.locator( "#bar-home" ).click();
	await expect( owner.locator( "#frame-place iframe" ) ).toHaveCount( 0 );
	expect( await read( await openApp( owner , host ) , "home" ) ).toBe( "Typed" );
});

test( "undo in the bar" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	await make( frame , "undo" );
	await make( frame , "other" );
	await set( frame , "other" , "Changed" );
	await type( frame , "undo" );
	await owner.locator( "#bar-undo" ).click();
	await isNew( owner );
	// It was the last thing that was done, so it is what went back, and nothing of it is lost.
	expect( await asked( owner ) ).toBe( false );
	expect( await read( await frameOf( owner ) , "undo" ) ).toBe( "undo" );
	expect( await read( await frameOf( owner ) , "other" ) ).toBe( "Changed" );
	await owner.locator( "#bar-redo" ).click();
	await expect.poll( async () => read( await frameOf( owner ) , "undo" ).catch( () => "" ) ).toBe( "Typed" );
});

test( "undo asks if the page cannot save it" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	await make( frame , "asks" );
	await set( frame , "asks" , "Changed" );
	await frame.evaluate( () => {
		globalThis.isOldPage = true;
		host.unsaved( true );
	});
	await owner.locator( "#bar-undo" ).click();
	await owner.locator( "#ask" ).getByRole( "button" , { name: "Stay" } ).click();
	await expect( owner.locator( "#ask" ) ).toBeHidden();
	expect( await frame.evaluate( () => globalThis.isOldPage ) ).toBe( true );
	expect( await read( frame , "asks" ) ).toBe( "Changed" );
	await owner.locator( "#bar-undo" ).click();
	await owner.locator( "#ask" ).getByRole( "button" , { name: "Go on" } ).click();
	await expect.poll( async () => read( await frameOf( owner ) , "asks" ).catch( () => "" ) ).toBe( "asks" );
});

test( "a look at an earlier time" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	await make( frame , "past" );
	await set( frame , "past" , "Changed" );
	await type( frame , "past" );
	await owner.evaluate( async () => {
		const page = Page.current;
		await Past.visit( { filter: {} , items: [] , people: new Map() } , { action: page.done.at( -1 ).action , at: new Date().toISOString() , what: "x" , docs: [] } );
	});
	await isNew( owner );
	const isAsked = await asked( owner );
	const title = await read( await openApp( owner , host ) , "past" );
	expect( isAsked || title === "Typed" ).toBe( true );
});

test( "the line that somebody else changed something" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const mine = await openApp( owner , host );
	await make( mine , "news" );
	await make( mine , "mine" );
	const second = await owner.context().newPage();
	const other = await openApp( second , host );
	expect( await read( other , "news" ) ).toBe( "news" );
	await expect.poll( () => second.evaluate( () => Live.last !== null ) ).toBe( true );
	await second.waitForTimeout( 1000 );
	await type( other , "mine" );
	await set( mine , "news" , "From elsewhere" );
	await second.locator( "#news-again" ).click( { timeout: 20_000 } );
	await isNew( second );
	const [ isAsked , title ] = [ await asked( second ) , await read( await frameOf( second ) , "mine" ) ];
	expect( isAsked || title === "Typed" ).toBe( true );
});
