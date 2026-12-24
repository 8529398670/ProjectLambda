// The layout of every screen at the sizes of phones, a tablet and a computer. Each test also
// leaves a picture of every screen in test-results/.
import { checkOf , expect , LONG , openNotes , SIZES , test } from "./notes.js";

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
		} );
	} );
}
