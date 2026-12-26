// The trash with docs that the host cannot read, and a host that does not tell the truth.
import { expect , test } from "./fixtures.js";
import { newId , openTest } from "./files.js";
import { testTrash , use } from "./trash.js";

test.use( { isReadable: false } );

testTrash();

// lie lets the host change its answers to one verb.
const lie = ( page , verb , work , given ) => page.evaluate( ( [ verb , work , given ] ) => {
	const change = ( 0 , eval )( `( ${work} )` );
	window.honest ??= Page.send;
	Page.send = async function ( page , request , beside ) {
		const answer = await window.honest.call( this , page , request , beside );
		return request.verb === verb && answer.result ? { ...answer , result: change( answer.result , given ) ?? answer.result } : answer;
	};
} , [ verb , String( work ) , given ] );
const honest = ( page ) => page.evaluate( () => { Page.send = window.honest; } );
const ask = ( page , verb , input ) => page.evaluate( async ( [ verb , input ] ) => ( await Page.send( Page.current , { verb , input: { collection: "cards" , ...input } } ) ).result , [ verb , input ] );

test( "a host cannot pass off a state as another" , async ( { owner } ) => {
	const frame = await openTest( owner );
	const [ id , other ] = [ newId() , newId() ];
	for ( const one of [ id , other ] ) {
		await use( frame , "docs" , "create" , "cards" , { title: `First of ${one}` } , { id: one } );
		await use( frame , "docs" , "delete" , "cards" , one );
		await use( frame , "docs" , "restore" , "cards" , one );
		await use( frame , "docs" , "set" , "cards" , one , { title: `Second of ${one}` } );
	}
	const [ oldest , others ] = [ ( await ask( owner , "docs.copies" , { id } ) ).items.at( -1 ) , ( await ask( owner , "docs.copies" , { id: other } ) ).items.at( -1 ) ];
	const wrong = async ( verb , work , given , name , ...rest ) => {
		await lie( owner , verb , work , given );
		const got = await use( frame , "docs" , name , "cards" , ...rest );
		await honest( owner );
		return got;
	};
	// A copy of another doc, also with this one's names, one with another number, and a broken one.
	const swap = ( result , item ) => ( { ...result , items: [ item ] } );
	const { uuid } = oldest;
	const broken = { ...oldest , sealed: { ...oldest.sealed , body: others.sealed.body } };
	for ( const item of [ others , { ...others , id , uuid } , { ...oldest , revision: 9 } , broken ] ) {
		expect( await wrong( "docs.copies" , swap , item , "copies" , id ) ).toBe( "bad_doc" );
		expect( await wrong( "docs.copies" , swap , item , "goBack" , id , 1 ) ).toBe( "bad_doc" );
	}
	expect( ( await use( frame , "docs" , "get" , "cards" , id ) ).revision ).toBe( 4 );

	// An older state than the last one comes back from the trash.
	await use( frame , "docs" , "delete" , "cards" , id );
	const older = ( { items , ...rest } , old ) => ( { ...rest , items: items.map( ( item ) => item.id === old.id ? { ...old , deleted: item.deleted } : item ) } );
	expect( await wrong( "docs.trash" , older , oldest , "restore" , id ) ).toBe( "bad_doc" );
	expect( await use( frame , "docs" , "restore" , "cards" , id ) ).toMatchObject( { revision: 6 } );
	expect( ( await use( frame , "docs" , "get" , "cards" , id ) ).data ).toEqual( { title: `Second of ${id}` } );
} );

test( "a host cannot let a doc end that has no time" , async ( { owner } ) => {
	const id = newId();
	let frame = await openTest( owner );
	await use( frame , "docs" , "create" , "cards" , { title: "Here" } , { id } );
	await use( frame , "docs" , "list" , "cards" );
	// It says so in both ways: with the doc, and with nothing left of it.
	const changes = await ask( owner , "docs.changes" , { after: "" } );
	const item = changes.items.find( ( item ) => item.id === id );
	const [ first , { sealed , ...bare } ] = [ { ...item , expired: true } , { ...item , expired: true } ];
	for ( const one of [ first , bare ] ) {
		frame = await openTest( owner );
		await use( frame , "docs" , "list" , "cards" );
		await owner.evaluate( async ( item ) => {
			const copy = Docs.copy( Page.current , Page.current.collections.find( ( { name } ) => name === "cards" ) );
			await copy.take( { items: [ item ] } , ++Copy.clock , false );
		} , one );
		expect( await use( frame , "docs" , "get" , "cards" , id ) ).toBe( "bad_doc" );
		// The rest of the collection still works.
		expect( await use( frame , "docs" , "create" , "cards" , {} ) ).toMatchObject( { revision: 1 } );
	}
} );
