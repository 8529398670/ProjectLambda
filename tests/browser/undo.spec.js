// Undo and redo of docs that the host cannot read, and a host that does not tell the truth.
import { expect , test } from "./fixtures.js";
import { newId , openTest } from "./files.js";
import { use } from "./trash.js";
import { ask , testUndo } from "./undo.js";

test.use( { isReadable: false } );

testUndo( { isReadable: false } );

test( "a note that is not right is refused" , async ( { owner } ) => {
	const frame = await openTest( owner );
	const [ id , other ] = [ newId() , newId() ];
	await use( frame , "docs" , "create" , "cards" , { title: "Milk" } , { id } );
	await use( frame , "docs" , "create" , "cards" , { title: "Other" } , { id: other } );
	await frame.evaluate( ( [ id , other ] ) => host.group( "Both" , async () => {
		await host.docs.set( "cards" , id , { title: "One" } );
		await host.docs.set( "cards" , other , { title: "Two" } );
		await host.docs.set( "cards" , id , { title: "Three" } );
	} ) , [ id , other ] );
	const lies = {
		"changed": ( [ one ] ) => { one.notes[ 0 ].note = one.notes[ 0 ].note.replace( /.{4}$/ , ( end ) => ( end === "AAAA" ? "BBBB" : "AAAA" ) ); },
		"of another doc": ( [ one , two ] ) => { one.notes[ 0 ] = two.notes[ 0 ]; },
		"in another order": ( docs ) => { docs.find( ( { notes } ) => notes.length === 2 ).notes.reverse(); },
		"with another revision": ( [ one ] ) => { one.notes[ 0 ].revision = 1; },
		"with another action": ( [ one ] ) => { one.notes[ 0 ].action = one.uuid; },
		"with another signature": ( [ one , two ] ) => { one.notes[ 0 ].signature = two.notes[ 0 ].signature; },
		"left out": ( docs ) => { docs.find( ( { notes } ) => notes.length === 2 ).notes.pop(); },
	};
	for ( const [ about , lie ] of Object.entries( lies ) ) {
		const isDone = await owner.evaluate( async ( lie ) => {
			const [ honest , change ] = [ Page.send , ( 0 , eval )( `( ${lie} )` ) ];
			Page.send = async function ( page , request , beside ) {
				const answer = await honest.call( this , page , request , beside );
				if ( request.verb === "actions.undo" && answer.result?.docs ) change( answer.result.docs );
				return answer;
			};
			try { return await Undo.press( "undo" ); } finally { Page.send = honest; }
		} , String( lie ) );
		expect( isDone , about ).toBe( false );
		await expect( owner.locator( "#manage-said" ) , about ).toContainText( "The host gave a doc that is not right" );
		expect( ( await ask( owner , "docs.get" , { collection: "cards" , id } ) ).data , about ).toEqual( { title: "Three" } );
	}
	expect( await owner.evaluate( () => Undo.press( "undo" ) ) ).toBe( true );
	expect( ( await ask( owner , "docs.get" , { collection: "cards" , id } ) ).data ).toEqual( { title: "Milk" } );
	expect( ( await ask( owner , "docs.get" , { collection: "cards" , id: other } ) ).data ).toEqual( { title: "Other" } );
} );
