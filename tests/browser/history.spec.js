// The history of docs that the host cannot read, a host that does not tell the truth about it,
// and that of the settings.
import { expect , fromMenu , test } from "./fixtures.js";
import { newId , openTest } from "./files.js";
import { testHistory } from "./history.js";
import { use } from "./trash.js";
import { ask } from "./undo.js";

test.use( { isReadable: false } );

testHistory();

test( "a past that is not right is refused" , async ( { owner } ) => {
	const frame = await openTest( owner );
	const id = newId();
	await use( frame , "docs" , "create" , "cards" , { title: "One" } , { id } );
	const action = await owner.evaluate( async () => ( await Undo.ask( Page.current , "actions.list" , { limit: 1 } ) ).items[ 0 ].action );
	for ( const title of [ "Two" , "Three" ] ) await use( frame , "docs" , "set" , "cards" , id , { title } );
	const lies = {
		"left out in between": ( notes ) => { notes.splice( 0 , 1 ); },
		"in another order": ( notes ) => { notes.reverse(); },
		"with another note": ( notes ) => { notes[ 0 ].note = notes[ 1 ].note; },
	};
	const read = ( lie ) => owner.evaluate( async ( [ lie , action , id ] ) => {
		const [ honest , change ] = [ Page.send , ( 0 , eval )( `( ${lie} )` ) ];
		Page.send = async function ( page , request , beside ) {
			const answer = await honest.call( this , page , request , beside );
			if ( request.verb === "docs.since" ) for ( const one of answer.result.docs ) if ( one.notes?.length === 2 ) change( one.notes );
			return answer;
		};
		Past.current = { base: Page.current.base , instance: Page.current.instance.id , action , at: new Date().toISOString() , what: "" , states: new Map() };
		Past.join( Page.current );
		const { result , error } = await Docs.answer( Page.current , { verb: "docs.get" , input: { collection: "cards" , id } } );
		Page.send = honest;
		Past.forget();
		return error?.code ?? result.data.title;
	} , [ String( lie ) , action , id ] );
	for ( const [ about , lie ] of Object.entries( lies ) ) expect( await read( lie ) , about ).toBe( "bad_doc" );
	expect( await read( () => {} ) ).toBe( "One" );
	expect( ( await ask( owner , "docs.get" , { collection: "cards" , id } ) ).data ).toEqual( { title: "Three" } );
} );

test( "the settings go back to a point" , async ( { owner } ) => {
	const send = ( verb , input ) => owner.evaluate( ( [ verb , input ] ) => Transport.send( verb , input ) , [ verb , input ] );
	await owner.goto( "/_host/collections" );
	await owner.locator( "#manage-body .card" ).first().waitFor();
	const instance = ( await send( "collections.all" , {} ) ).instances[ 0 ].id;
	const names = async () => ( await send( "collections.all" , {} ) ).items.map( ( { text } ) => text ).filter( ( text ) => text.includes( "past-" ) );
	await send( "collections.save" , { instance , text: "name: past-one\n" } );
	await send( "collections.save" , { instance , text: "name: past-two\n" } );
	await fromMenu( owner , "#bar-history" );
	const row = owner.locator( "#history .shell-row" , { hasText: "past-one was added" } );
	await row.getByRole( "button" , { name: /^Go back to this point/ } ).click();
	await owner.locator( "#ask-yes" ).click();
	await expect( owner.locator( "#manage-said" ) ).toContainText( "Back at" );
	expect( await names() ).toEqual( [ "name: past-one\n" ] );
	await owner.locator( "#manage-said" ).getByRole( "button" , { name: "Undo" } ).click();
	await expect.poll( names ).toHaveLength( 2 );
	const { items } = await send( "settings.changes" , {} );
	await send( "settings.undo" , { direction: "undo" , to: items[ 1 ].number - 1 } );
} );
