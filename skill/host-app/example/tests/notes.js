// What the tests of the notes share. The host that they run against, and most of what they do
// with it, come from the host's own tests, in the folder beside this repo.
import { appFrameOf as frameOf , expect , forgetNames , invite , isOpen , join } from "../../ProjectLambda/tests/browser/fixtures.js";
import { answering , run } from "../../ProjectLambda/tests/browser/share.js";

export { appFrameOf as frameOf , breakCalls , expect , isKept , mendCalls , openAway , refuseCalls , test } from "../../ProjectLambda/tests/browser/fixtures.js";
export { comeBack , goAway , isSent } from "../../ProjectLambda/tests/browser/waiting.js";
export { checkOf , LONG , SIZES } from "../../ProjectLambda/tests/browser/fits.js";
export { answering , run };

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

// What the tests of notes with other people share.

// openFor opens the page for a person, at a view, and gives its frame.
export async function openFor( page , host , view = "" ) {
	await page.goto( `${host.address}/notes${view}` );
	return frameOf( page );
}

// The ID of the account of the person who has this page.
export const accountOf = ( frame ) => frame.evaluate( () => host.me.id );

// The data of a note, as the host has it.
export const noteOf = ( frame , id ) => run( frame , ( id ) => host.docs.get( "notes" , id ).then( ( { data } ) => data ) , id );

// change writes into a note as a page or a lambda could, with no field involved.
export const change = ( frame , id , fields ) => run( frame , ( id , fields ) => host.docs.set( "notes" , id , fields ).then( () => "" ) , id , fields );

// together runs with the owner and somebody else, who has never been at the host. work gets
// their page and the context in which it is, with the size of a window if asked.
export async function together( { owner , browser , host } , name , work , options = {} ) {
	await forgetNames( owner );
	const link = await invite( owner , host );
	const context = await browser.newContext( options );
	try {
		const page = await context.newPage();
		await join( page , link , name );
		await isOpen( page );
		await owner.evaluate( () => Letting.vouch() );
		await work( { page , context } );
	} finally {
		await context.close();
	}
}

// party makes one note, shares it with a person who can change it, or only read it, and opens it
// for both. work gets the pages, the ID of the note, and the frames of the owner, called mine, and
// of the other.
export async function party( { owner , browser , host } , { can = "change" , note = { title: "Plan" , text: "" } } , work , options = {} ) {
	let frame = await openNotes( owner , [ note ] );
	const id = await frame.evaluate( async () => ( await host.docs.list( "notes" ) )[ 0 ].id );
	await together( { owner , browser , host } , "Ann" , async ( { page } ) => {
		// The invitation was made in another page.
		const mine = await openFor( owner , host , `/note/${id}` );
		const other = await accountOf( await openFor( page , host ) );
		// The host asks the owner before the first share of an app.
		expect( await answering( owner , "yes" , () => run( mine , ( id , account , can ) => host.docs.share( "notes" , id , [ { account , can } ] ).then( () => "" ) , id , other , can ) ) ).toBe( "" );
		const theirs = await openFor( page , host , `/note/${id}` );
		await work( { mine , theirs , page , id , other } );
	} , options );
}
