// The host swaps what two known people are called. Nothing is forged.
import { expect , test } from "./fixtures.js";
import { answering , make , openApp , run , share , together } from "./share.js";
import { set , syncAll } from "./forging.js";
test.use( { isAlone: "swapped_names" } );
test.setTimeout( 240_000 );

for ( const isLying of [ false , true ] ) test( `a doc for Alex${isLying ? ", and the host swaps the names of Alex and Blake" : ""}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , `Alex${isLying}` , async ( { other: alex } ) => {
		await together( { owner , browser , host } , `Blake${isLying}` , async ( { page: theirs , mine , other: blake } ) => {
			// Both had something before, so this browser knows them well.
			await make( mine , `known-${isLying}` );
			await answering( owner , "yes" , () => share( mine , `known-${isLying}` , [ { account: alex , can: "read" } , { account: blake , can: "read" } ] ) );
			const again = await openApp( owner , host );
			await syncAll( owner );
			await make( again , `only-${isLying}` );
			await set( again , `only-${isLying}` , "only for Alex" );
			await owner.evaluate( ( [ alex , blake , isLying ] ) => {
				window.asked = [];
				Ask.show = async ( heading , text ) => { window.asked.push( text ); return !text.includes( "known here as" ); };
				const { ask } = Docs;
				Docs.ask = async function( page , verb , input , ...rest ) {
					const answer = await ask.call( this , page , verb , input , ...rest );
					if ( verb !== "people.find" || !isLying ) return answer;
					const other = new Map( [ [ alex , blake ] , [ blake , alex ] ] );
					const names = new Map( [ [ alex , "AlexTRUE" ] , [ blake , "BlakeTRUE" ] ].map( ( [ id , name ] ) => [ id , name.replace( "TRUE" , "true" ) ] ) );
					return { ...answer , items: answer.items.map( ( one ) => other.has( one.id ) ? { ...one , name: names.get( other.get( one.id ) ) } : one ) };
				};
			} , [ alex , blake , isLying ] );
			// The page does what a page with a list of people does: it takes whoever is called Alex.
			const members = await run( again , ( id , name ) => host.people.find( name.slice( 0 , 1 ) ).then( ( all ) => all.find( ( one ) => one.name === name ) ).then( ( one ) => host.docs.share( "cards" , id , [ { account: one.id ?? one.account , can: "read" } ] ) ).then( ( { members } ) => members.map( ( { name , is_unchecked } ) => `${name} ${is_unchecked}` ) , ( error ) => error.code ?? String( error ) ) , `only-${isLying}` , `Alex${isLying}` );
			const asked = await owner.evaluate( () => window.asked );
			const blakeReads = await run( await openApp( theirs , host ) , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.title ) , `only-${isLying}` );
			expect( blakeReads ).toBe( "not_found" );
			if ( isLying ) expect( asked.join( " " ) ).toContain( "Alextrue (known here as Blaketrue)" );
		});
	});
});

test( "a second group with the same name asks nothing until somebody gets into it" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Casey" , async ( { page: theirs , mine , other: casey } ) => {
		await owner.evaluate( () => {
			window.asked = [];
			Ask.show = async ( heading , text ) => { window.asked.push( text ); return true; };
		});
		const twins = () => owner.evaluate( () => window.asked.filter( ( text ) => /has that name too|somebody else is known here/.test( text ) ).length );
		const makeGroup = ( frame , members = [] ) => run( frame , ( members ) => host.groups.create( "Trip" , members ).then( ( { id } ) => id ) , members );
		const shareWith = ( id , group ) => share( mine , id , [ { group , can: "read" } ] );
		const add = ( group ) => run( mine , ( group , account ) => host.groups.change( group , { account , can: "read" } ).then( () => "" ) , group , casey );
		for ( const id of [ "trip-one" , "trip-two" , "trip-three" , "trip-four" ] ) await make( mine , id );
		const [ first , second ] = [ await makeGroup( mine ) , await makeGroup( mine ) ];
		await shareWith( "trip-one" , first );
		await add( first );
		await shareWith( "trip-two" , second );
		expect( await twins() ).toBe( 0 );
		await add( second );
		expect( await twins() ).toBe( 1 );

		// Casey makes one that is called the same, with the owner in it.
		const me = await owner.evaluate( () => Page.current.me.id );
		const strange = await openApp( theirs , host );
		await theirs.evaluate( () => { Ask.show = async () => true; } );
		await shareWith( "trip-three" , await makeGroup( strange , [ { account: me , can: "read" } ] ) );
		expect( await twins() ).toBeGreaterThan( 1 );

		// Once both are deleted, the name is free.
		for ( const id of [ first , second ] ) await run( mine , ( id ) => host.groups.delete( id ) , id );
	});
});
