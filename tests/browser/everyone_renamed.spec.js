// The host says that the group of everyone is one that is called Board.
import { expect , frameOf , test } from "./fixtures.js";
import { answering , make , openApp , run , settle , share , together } from "./share.js";
import { syncAll } from "./forging.js";
test.use( { isAlone: "everyone_renamed" } );
test.setTimeout( 300_000 );

for ( const isLying of [ false , true ] ) test( `a doc for a group, and the host lies: ${isLying}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , `Alex${isLying}` , async ( { page: theirs , other: alex } ) => {
		await settle( owner , "cards" , "new_docs: {encryption: end-to-end, seen_by: everyone}" );
		await openApp( owner , host );
		await owner.evaluate( () => Sharing.keepUp( Page.current ) );
		await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
		await openApp( owner , host );
		await owner.evaluate( ( isLying ) => {
			window.asked = [];
			Ask.show = async ( heading , text ) => { window.asked.push( text ); return !/known here|another|differently/i.test( text ); };
			window.everyone = Crypt.listFor( "list.everyone" , [ Page.current.instance.id ] );
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				const answer = await ask.call( this , page , verb , input , ...rest );
				const walk = ( value ) => {
					if ( Array.isArray( value ) ) return value.map( walk );
					if ( value === null || typeof value !== "object" ) return value;
					const next = Object.fromEntries( Object.entries( value ).map( ( [ key , one ] ) => [ key , walk( one ) ] ) );
					if ( isLying && "is_everyone" in next && [ next.id , next.group ].includes( window.everyone ) ) Object.assign( next , { is_everyone: false , name: "Board" } );
					return next;
				};
				return walk( answer );
			};
		} , isLying );
		const mine = await frameOf( owner );
		await make( mine , `only-${isLying}` );
		const groups = await run( mine , () => host.groups.list().then( ( all ) => all.map( ( { id , name , is_everyone } ) => ( { id , name , is_everyone } ) ) ) );
		const board = groups.find( ( { name } ) => name === ( isLying ? "Board" : "Everyone" ) );
		const shared = await share( mine , `only-${isLying}` , [ { group: board?.id ?? "" , can: "read" } ] );
		const asked = await owner.evaluate( () => window.asked );
		const reads = await run( await openApp( theirs , host ) , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.title ) , `only-${isLying}` );
		expect( reads ).toBe( isLying ? "not_found" : `only-${isLying}` );
	});
});
