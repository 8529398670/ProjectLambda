// What the trash and old copies do is the same for docs that the host can read and for those
// that it cannot.
import { another , expect , fromMenu , signIn , test } from "./fixtures.js";
import { get as getFile , newId , openTest , put , withDoc } from "./files.js";

// use runs a function of host.docs or host.files, and gives the result or the code of the error.
export const use = ( frame , kind , name , ...given ) => frame.evaluate( ( [ kind , name , given ] ) => host[ kind ][ name ]( ...given ).then( ( result ) => result ?? "fine" , ( error ) => error.code ) , [ kind , name , given ] );

const body = ( page ) => page.locator( "#manage-body" );
const rowOf = ( page , name ) => body( page ).locator( "div.shell-row" , { hasText: name } );

async function press( place , name ) {
	await place.getByRole( "button" , { name , exact: true } ).click();
}

export function testTrash() {
	test( "a deleted doc comes back with its files" , async ( { owner , browser , host } ) => {
		const { frame , id } = await withDoc( owner );
		const file = await put( frame , id , "Kept" );
		await use( frame , "docs" , "delete" , "cards" , id );
		expect( await use( frame , "docs" , "get" , "cards" , id ) ).toBe( "not_found" );
		expect( await use( frame , "docs" , "create" , "cards" , {} , { id } ) ).toBe( "id_taken" );
		expect( await use( frame , "docs" , "set" , "cards" , id , {} , { create: true } ) ).toBe( "not_found" );
		const found = ( await use( frame , "docs" , "trash" , "cards" ) ).find( ( doc ) => doc.id === id );
		expect( found ).toMatchObject( { id , revision: 1 , data: { title: "Milk" } } );
		expect( Date.parse( found.deleted.until ) - Date.parse( found.deleted.at ) ).toBe( 30 * 24 * 60 * 60 * 1000 );
		// Another browser brings it back, and this one sees that.
		await another( browser , async ( page ) => {
			await signIn( page , await host.link() );
			const other = await openTest( page , host.address );
			expect( await use( other , "docs" , "restore" , "cards" , id ) ).toMatchObject( { id , revision: 3 } );
			expect( ( await use( other , "docs" , "get" , "cards" , id ) ).data ).toEqual( { title: "Milk" } );
			expect( ( await getFile( other , file.id ) ).text ).toBe( "Kept" );
			expect( await use( frame , "docs" , "get" , "cards" , id ) ).toMatchObject( { revision: 3 , data: { title: "Milk" } } );
			expect( ( await use( frame , "docs" , "trash" , "cards" ) ).filter( ( doc ) => doc.id === id ) ).toEqual( [] );
			expect( await use( frame , "docs" , "restore" , "cards" , id ) ).toBe( "not_found" );
			// Once more, and then for good, while the other one hears nothing of it.
			await use( frame , "docs" , "delete" , "cards" , id );
			expect( await use( frame , "docs" , "purge" , "cards" , id ) ).toBe( "fine" );
			expect( await use( frame , "docs" , "restore" , "cards" , id ) ).toBe( "gone_for_good" );
			expect( await use( frame , "docs" , "create" , "cards" , { title: "New" } , { id } ) ).toMatchObject( { revision: 1 } );
			for ( const each of [ frame , other ] ) expect( ( await use( each , "docs" , "get" , "cards" , id ) ).data ).toEqual( { title: "New" } );
			expect( ( await use( other , "docs" , "list" , "cards" ) ).filter( ( doc ) => doc.id === id ) ).toHaveLength( 1 );
			expect( await use( other , "files" , "get" , file.id ) ).toBe( "no_file" );
		} );
	} );

	test( "earlier states of a doc" , async ( { owner } ) => {
		const { frame , id } = await withDoc( owner );
		// The changes that one person makes within minutes leave one state, but deleting keeps it.
		await use( frame , "docs" , "delete" , "cards" , id );
		await use( frame , "docs" , "restore" , "cards" , id );
		for ( const title of [ "Bread" , "Eggs" ] ) await use( frame , "docs" , "set" , "cards" , id , { title } );
		const { items , next } = await use( frame , "docs" , "copies" , "cards" , id );
		expect( items.length ).toBeGreaterThan( 0 );
		expect( next ).toBe( null );
		const oldest = items.at( -1 );
		expect( oldest ).toMatchObject( { id , revision: 1 , data: { title: "Milk" } } );
		expect( await use( frame , "docs" , "goBack" , "cards" , id , 1 ) ).toMatchObject( { id , revision: 6 } );
		expect( ( await use( frame , "docs" , "get" , "cards" , id ) ).data ).toEqual( { title: "Milk" } );
		expect( await use( frame , "docs" , "goBack" , "cards" , id , 0 ) ).toBe( "bad_input" );
		expect( await use( frame , "docs" , "goBack" , "cards" , newId() , 1 ) ).toBe( "not_found" );
		expect( await use( frame , "docs" , "copies" , "cards" , newId() ) ).toBe( "not_found" );
	} );

	test( "a file in the trash" , async ( { owner } ) => {
		const { frame , id } = await withDoc( owner );
		const [ first , second , third ] = [ await put( frame , id , "One" , { name: "one.txt" } ) , await put( frame , id , "Two" ) , await put( frame , id , "Three" ) ];
		await use( frame , "files" , "delete" , first.id );
		await use( frame , "files" , "delete" , second.id );
		await use( frame , "files" , "delete" , third.id , { forGood: true } );
		const mine = ( await use( frame , "files" , "trash" , "cards" ) ).filter( ( file ) => file.doc === id );
		expect( mine.map( ( file ) => file.id ).sort() ).toEqual( [ first.id , second.id ].sort() );
		expect( mine.find( ( file ) => file.id === first.id ) ).toMatchObject( { name: "one.txt" , size: 3 , collection: "cards" } );
		await use( frame , "files" , "restore" , first.id );
		expect( ( await getFile( frame , first.id ) ).text ).toBe( "One" );
		await use( frame , "files" , "purge" , second.id );
		expect( await use( frame , "files" , "restore" , second.id ) ).toBe( "no_file" );
		expect( ( await use( frame , "files" , "list" , "cards" , id ) ).map( ( file ) => file.id ) ).toEqual( [ first.id ] );
	} );

	test( "a doc deletes itself" , async ( { owner } ) => {
		const frame = await openTest( owner );
		const [ id , kept ] = [ newId() , newId() ];
		const at = new Date( Math.ceil( Date.now() / 1000 ) * 1000 + 3000 ).toISOString();
		expect( await use( frame , "docs" , "create" , "cards" , {} , { id , delete_at: "soon" } ) ).toBe( "bad_input" );
		expect( await use( frame , "docs" , "create" , "cards" , {} , { id , delete_at: "2020-01-01T00:00:00Z" } ) ).toBe( "bad_input" );
		for ( const one of [ id , kept ] ) await use( frame , "docs" , "create" , "cards" , { title: "Short" } , { id: one , delete_at: at } );
		expect( Date.parse( ( await use( frame , "docs" , "get" , "cards" , id ) ).delete_at ) ).toBe( Date.parse( at ) );
		await use( frame , "docs" , "set" , "cards" , kept , {} , { delete_at: null } );
		await owner.waitForTimeout( Date.parse( at ) - Date.now() + 1500 );
		expect( await use( frame , "docs" , "get" , "cards" , id ) ).toBe( "not_found" );
		const left = ( await use( frame , "docs" , "list" , "cards" ) ).map( ( doc ) => doc.id );
		expect( [ left.includes( id ) , left.includes( kept ) ] ).toEqual( [ false , true ] );
		const found = ( await use( frame , "docs" , "trash" , "cards" ) ).find( ( doc ) => doc.id === id );
		expect( found ).toMatchObject( { data: { title: "Short" } , deleted: { by: null } } );
		expect( await use( frame , "docs" , "restore" , "cards" , id ) ).toMatchObject( { id } );
		expect( ( await use( frame , "docs" , "get" , "cards" , id ) ).delete_at ).toBe( undefined );
	} );

	test( "the trash on its screen" , async ( { owner } ) => {
		const frame = await openTest( owner );
		const title = `Listed ${newId()}`;
		for ( const n of [ 1 , 2 ] ) {
			const { id } = await use( frame , "docs" , "create" , "cards" , { n , title: `${title} ${n}` } );
			await use( frame , "docs" , "delete" , "cards" , id );
		}
		await fromMenu( owner , "#bar-trash" );
		await expect( rowOf( owner , title ) ).toHaveCount( 2 );
		await expect( rowOf( owner , `${title} 1` ) ).toContainText( "cards" );
		await press( rowOf( owner , `${title} 1` ) , "Put back" );
		await expect( owner.locator( "#manage-said" ) ).toHaveText( "It is back." );
		await expect( rowOf( owner , title ) ).toHaveCount( 1 );
		await press( rowOf( owner , title ) , "Delete for good" );
		await press( rowOf( owner , title ) , "Press again" );
		await expect( owner.locator( "#manage-said" ) ).toHaveText( "It is deleted for good." );
		await expect( rowOf( owner , title ) ).toHaveCount( 0 );
		const after = await openTest( owner );
		expect( ( await use( after , "docs" , "list" , "cards" ) ).filter( ( doc ) => doc.data.title?.startsWith( title ) ) ).toHaveLength( 1 );
	} );
}
