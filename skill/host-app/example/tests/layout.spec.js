// The layout of every screen at the sizes of phones, a tablet and a computer. Each test also
// leaves a picture of every screen in test-results/.
import { checkOf , expect , LONG , openNotes , party , SIZES , test } from "./notes.js";

// The faces of who has a note or is there are small and have to fit too.
const SHARED = { also: ".host-face" };

// A note that is shared stays shared, so these have a host of their own.
test.use( { isAlone: "notes layout" } );

for ( const [ name , { touch , ...viewport } ] of Object.entries( SIZES ) ) {
	test.describe( `on ${name}` , () => {
		test.use( { viewport , hasTouch: touch , isMobile: ( { browserName } , use ) => use( touch && browserName !== "firefox" ) } );

		test( "every screen fits" , async ( { owner } , info ) => {
			const check = checkOf( owner , info , touch );
			const notes = Array.from( { length: 15 } , ( _ , at ) => ( { title: at === 1 ? `A ${LONG}` : `Note ${at + 1}, with a title that takes more than one line` , text: LONG } ) );
			const frame = await openNotes( owner , notes );
			await frame.locator( ".row-button" ).first().waitFor();
			await check( "list" );
			await frame.locator( "#list-count" ).click();
			await expect( frame.locator( "#list-counted" ) ).not.toBeEmpty();
			await check( "counted" );
			await frame.locator( ".row-button" ).first().click();
			await frame.locator( "#note-title" ).waitFor();
			await check( "note" );
			await frame.locator( "#note-delete" ).click();
			await check( "delete" );
		});

		test( "a note that is shared, with somebody there, and a note that is only read, fit" , async ( { owner , browser , host } , info ) => {
			const options = { viewport , hasTouch: touch , isMobile: touch && browser.browserType().name() !== "firefox" };
			const note = { title: `A ${LONG}` , text: LONG };
			await party( { owner , browser , host } , { note } , async ( { mine } ) => {
				await expect( mine.locator( "#note-here .host-face" ) ).toHaveCount( 1 );
				await checkOf( owner , info , touch , SHARED )( "shared-note" );
			} , options );
			await party( { owner , browser , host } , { can: "read" , note } , async ( { theirs , page } ) => {
				const check = checkOf( page , info , touch , SHARED );
				await expect( theirs.locator( "#note-read-only" ) ).toBeVisible();
				await check( "reader-note" );
				await theirs.locator( "#note-back" ).click();
				await expect( theirs.locator( ".row-mark:visible" ) ).toHaveCount( 1 );
				await check( "reader-list" );
			} , options );
		});
	});
}
