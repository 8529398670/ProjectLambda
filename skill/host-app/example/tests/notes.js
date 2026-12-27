// What the tests of the notes share.
import { appFrameOf as frameOf } from "../../ProjectLambda/tests/browser/fixtures.js";

export { appFrameOf as frameOf , breakCalls , expect , isKept , mendCalls , openAway , refuseCalls , test } from "../../ProjectLambda/tests/browser/fixtures.js";
export { comeBack , isSent } from "../../ProjectLambda/tests/browser/waiting.js";
export { checkOf , LONG , SIZES } from "../../ProjectLambda/tests/browser/fits.js";

// openNotes starts with these notes and no others, and gives the frame of the page.
export async function openNotes( page , notes = [] ) {
	await page.goto( "/notes" );
	const frame = await frameOf( page );
	await frame.evaluate( async ( notes ) => {
		for ( const { id } of await host.docs.list( "notes" ) ) await host.docs.delete( "notes" , id );
		for ( const note of notes ) await host.docs.create( "notes" , note );
	} , notes );
	await page.goto( "/notes" );
	return frameOf( page );
}
