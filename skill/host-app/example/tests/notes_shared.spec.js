// Notes with other people: two at one note, one away, one who only reads, and a share that ends.
import { change , comeBack , expect , goAway , isSent , noteOf , party , run , test } from "./notes.js";

// This file has a host of its own, because a note that is shared stays shared.
test.use( { isAlone: "notes shared" } );

const title = ( frame ) => frame.locator( "#note-title" );
const text = ( frame ) => frame.locator( "#note-text" );

test( "two people write in one note at the same time, in different fields, and both texts stay" , async ( { owner , browser , host } ) => {
	await party( { owner , browser , host } , {} , async ( { mine , theirs , id } ) => {
		// Each sees who else is there.
		await expect( mine.locator( "#note-here .host-face" ) ).toHaveText( [ "A" ] );
		await expect( theirs.locator( "#note-here .host-face" ) ).toHaveText( [ "S" ] );
		await Promise.all( [ title( mine ).fill( "Plan B" ) , text( theirs ).fill( "Some words" ) ] );
		for ( const frame of [ mine , theirs ] ) {
			await expect( title( frame ) ).toHaveValue( "Plan B" );
			await expect( text( frame ) ).toHaveValue( "Some words" );
		}
		await expect.poll( () => noteOf( mine , id ) ).toEqual( { title: "Plan B" , text: "Some words" } );

		// What somebody has typed and not saved yet is put together with what the other wrote.
		await text( theirs ).fill( "Mine" );
		expect( await change( mine , id , { text: "Theirs" } ) ).toBe( "" );
		await expect( text( theirs ) ).toHaveValue( "Theirs Mine" );
		await expect.poll( () => noteOf( mine , id ).then( ( data ) => data.text ) ).toBe( "Theirs Mine" );
		await expect( text( mine ) ).toHaveValue( "Theirs Mine" );
	});
});

test( "two people type in one text at the same time, and every word stays" , async ( { owner , browser , host } ) => {
	await party( { owner , browser , host } , { note: { title: "Plan" , text: "middle" } } , async ( { mine , theirs , page , id } ) => {
		for ( const frame of [ mine , theirs ] ) await expect( text( frame ) ).toHaveValue( "middle" );
		await text( mine ).focus();
		await text( mine ).evaluate( ( field ) => field.setSelectionRange( 0 , 0 ) );
		await text( theirs ).focus();
		await text( theirs ).evaluate( ( field ) => field.setSelectionRange( 6 , 6 ) );
		await Promise.all( [
			owner.keyboard.type( "one two three four five " , { delay: 80 } ),
			page.keyboard.type( " six seven eight nine ten" , { delay: 80 } ),
		]);
		const all = "one two three four five middle six seven eight nine ten";
		for ( const frame of [ mine , theirs ] ) await expect( text( frame ) ).toHaveValue( all );
		await expect.poll( () => noteOf( mine , id ).then( ( data ) => data.text ) ).toBe( all );
	});
});

test( "what was just typed is there after going home at once" , async ( { owner , browser , host } ) => {
	await party( { owner , browser , host } , {} , async ( { theirs , mine , page , id } ) => {
		await text( theirs ).fill( "Just now" );
		await page.locator( "#bar-home" ).click();
		await expect( page.locator( "#frame-place iframe" ) ).toHaveCount( 0 );
		await expect.poll( () => noteOf( mine , id ).then( ( data ) => data.text ) ).toBe( "Just now" );
	});
});

test( "a field that somebody has not changed follows the other, and keeps the cursor by its words" , async ( { owner , browser , host } ) => {
	await party( { owner , browser , host } , { note: { title: "Plan" , text: "Some words" } } , async ( { mine , theirs , page , id } ) => {
		await expect( text( theirs ) ).toHaveValue( "Some words" );
		await text( theirs ).focus();
		await text( theirs ).evaluate( ( field ) => field.setSelectionRange( 5 , 5 ) );
		// The other puts words before the cursor.
		expect( await change( mine , id , { text: "Oh, Some words" } ) ).toBe( "" );
		await expect( text( theirs ) ).toHaveValue( "Oh, Some words" );
		expect( await text( theirs ).evaluate( ( field ) => [ field.selectionStart , field.selectionEnd ] ) ).toEqual( [ 9 , 9 ] );
		// And behind it.
		expect( await change( mine , id , { text: "Oh, Some words and more" } ) ).toBe( "" );
		await expect( text( theirs ) ).toHaveValue( "Oh, Some words and more" );
		expect( await text( theirs ).evaluate( ( field ) => field.selectionStart ) ).toBe( 9 );
		await expect( text( theirs ) ).toBeFocused();
		// What is typed goes where the cursor is, and is saved.
		await page.keyboard.type( "X" );
		await expect.poll( () => noteOf( mine , id ) ).toEqual( { title: "Plan" , text: "Oh, Some Xwords and more" } );
	});
});

test( "one is away and changes a note, and when it is back both have all of it" , async ( { owner , browser , host } ) => {
	await party( { owner , browser , host } , {} , async ( { mine , theirs , page , id } ) => {
		await goAway( page );
		await text( theirs ).fill( "Written away" );
		await expect( page.locator( "#waiting-line" ) ).toContainText( "Changes that wait: 1" );
		await title( mine ).fill( "Plan C" );
		await expect.poll( () => noteOf( mine , id ) ).toEqual( { title: "Plan C" , text: "" } );
		await comeBack( page );
		await isSent( page );
		for ( const frame of [ mine , theirs ] ) {
			await expect( title( frame ) ).toHaveValue( "Plan C" );
			await expect( text( frame ) ).toHaveValue( "Written away" );
		}
		expect( await noteOf( mine , id ) ).toEqual( { title: "Plan C" , text: "Written away" } );
	});
});

test( "somebody who may only read sees a note change, and has nothing to change it with" , async ( { owner , browser , host } ) => {
	await party( { owner , browser , host } , { can: "read" , note: { title: "Plan" , text: "Words" } } , async ( { mine , theirs , id , other } ) => {
		await expect( theirs.locator( "#note-read-only" ) ).toHaveText( "You can read this note but not change it." );
		await expect( mine.locator( "#note-read-only" ) ).toBeHidden();
		for ( const field of [ title( theirs ) , text( theirs ) ] ) await expect( field ).toHaveJSProperty( "readOnly" , true );
		await expect( theirs.locator( "#note-delete" ) ).toBeHidden();
		expect( await change( theirs , id , { text: "Mine" } ) ).toBe( "read_only" );

		// What the owner writes is there at once.
		await title( mine ).fill( "Plan B" );
		await expect( title( theirs ) ).toHaveValue( "Plan B" );

		// More rights change the page while it is open, and so do fewer.
		expect( await run( mine , ( id , account ) => host.docs.share( "notes" , id , [ { account , can: "change" } ] ).then( () => "" ) , id , other ) ).toBe( "" );
		await expect( title( theirs ) ).toHaveJSProperty( "readOnly" , false );
		await expect( theirs.locator( "#note-read-only" ) ).toBeHidden();
		await expect( theirs.locator( "#note-delete" ) ).toBeVisible();
		await run( mine , ( id , account ) => host.docs.share( "notes" , id , [ { account , can: "read" } ] ).then( () => "" ) , id , other );
		await expect( title( theirs ) ).toHaveJSProperty( "readOnly" , true );
		await expect( theirs.locator( "#note-delete" ) ).toBeHidden();

		// In the list a note of somebody else has a mark, and one of the own has none.
		await theirs.locator( "#note-back" ).click();
		await expect( theirs.getByRole( "button" , { name: "Plan B" } ) ).toBeVisible();
		await expect( theirs.locator( ".row-mark:visible" ) ).toHaveCount( 1 );
		await expect( theirs.getByRole( "img" , { name: "Shared with you" } ) ).toBeVisible();
		await mine.locator( "#note-back" ).click();
		await expect( mine.getByRole( "button" , { name: "Plan B" } ) ).toBeVisible();
		await expect( mine.locator( ".row-mark:visible" ) ).toHaveCount( 0 );
		// The list is live too.
		await change( mine , id , { title: "Plan E" } );
		await expect( theirs.getByRole( "button" , { name: "Plan E" } ) ).toBeVisible();
		await expect( mine.getByRole( "button" , { name: "Plan E" } ) ).toBeVisible();
		await expect( theirs.locator( "#list-add" ) ).toBeVisible();
	});
});

test( "a note that is not shared any more, while it is open, is not there for the other" , async ( { owner , browser , host } ) => {
	await party( { owner , browser , host } , { note: { title: "Plan" , text: "Words" } } , async ( { mine , theirs , id , other } ) => {
		await expect( title( theirs ) ).toHaveValue( "Plan" );
		await run( mine , ( id , account ) => host.docs.unshare( "notes" , id , [ { account } ] ).then( () => "" ) , id , other );
		await expect( theirs.locator( "#note-missing" ) ).toBeVisible();
		await expect( theirs.locator( "#note-fields" ) ).toBeHidden();
		await expect( theirs.locator( "#note-share" ) ).toBeHidden();
		await theirs.locator( "#note-back" ).click();
		await expect( theirs.locator( "#list-empty" ) ).toBeVisible();
		// The owner still has it, with nobody else there.
		await expect( title( mine ) ).toHaveValue( "Plan" );
		await expect( mine.locator( "#note-here" ) ).toBeHidden();
	});
});
