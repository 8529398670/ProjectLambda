import { breakCalls , expect , frameOf , mendCalls , openNotes , test } from "./notes.js";

const row = ( frame , name ) => frame.getByRole( "button" , { name , exact: true } );

test( "a note is written, found again and deleted" , async ( { owner } ) => {
	let frame = await openNotes( owner );
	await expect( frame.locator( "#list-empty" ) ).toBeVisible();
	await frame.locator( "#list-add" ).click();
	await expect( owner ).toHaveURL( /\/notes\/note\/.+/ );
	await frame.locator( "#note-title" ).fill( "Oat milk" );
	await frame.locator( "#note-text" ).fill( "Two cartons" );
	await frame.locator( "#note-back" ).click();
	await row( frame , "Oat milk" ).click();
	await expect( frame.locator( "#note" ) ).toBeVisible();
	await expect( frame.locator( "#note-text" ) ).toHaveValue( "Two cartons" );

	// The address leads to the note, also after a reload.
	await owner.reload();
	frame = await frameOf( owner );
	await expect( frame.locator( "#note-title" ) ).toHaveValue( "Oat milk" );
	await owner.goBack();
	await expect( frame.locator( "#list" ) ).toBeVisible();
	await owner.goForward();
	await frame.locator( "#note-delete" ).click();
	await owner.getByRole( "button" , { name: "Keep" } ).click();
	await frame.locator( "#note-delete" ).click();
	await owner.getByRole( "button" , { name: "Delete" } ).click();
	await expect( frame.locator( "#list-empty" ) ).toBeVisible();
} );

test( "the words are counted" , async ( { owner } ) => {
	const frame = await openNotes( owner , [ { title: "Oat milk" , text: "Two cartons" } , { title: "Bread" } ] );
	await frame.locator( "#list-count" ).click();
	await expect( frame.locator( "#list-counted" ) ).toHaveText( "Notes: 2, words: 5" );
} );

test( "what was not saved is saved later" , async ( { owner } ) => {
	const frame = await openNotes( owner , [ { title: "Bread" , text: "" } ] );
	await row( frame , "Bread" ).click();
	await breakCalls( owner , "^docs\\.(batch|put)$" );
	await frame.locator( "#note-text" ).fill( "Rye" );
	await expect( frame.locator( "#message" ) ).toBeVisible( { timeout: 45_000 } );
	await mendCalls( owner );
	await frame.locator( "#message-again" ).click();
	await expect( frame.locator( "#message" ) ).toBeHidden();
	await expect.poll( () => frame.evaluate( async () => ( await host.docs.list( "notes" ) )[ 0 ].data.text ) ).toBe( "Rye" );
} );

test( "a note that is gone" , async ( { owner } ) => {
	await owner.goto( "/notes/note/none" );
	await expect( ( await frameOf( owner ) ).locator( "#note-missing" ) ).toBeVisible();
} );
