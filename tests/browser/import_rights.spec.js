// A sealed export comes back on the same host, which says something else about who had its docs.
import { expect , test } from "./fixtures.js";
import { syncAll } from "./forging.js";
import { answering , listed , make , openApp , read , run , settle , share , together } from "./share.js";
import { body , button , choose , exportSealed } from "./exporting.js";
test.use( { isAlone: "import_rights" } );
test.setTimeout( 300_000 );

for ( const kind of [ "none" , "everyone" , "more rights" ] ) test( `an import, and the host lies: ${kind}` , async ( { owner , browser , host } , info ) => {
	const id = `trip${kind.length}`;
	const place = info.outputPath( "test.export" );
	await together( { owner , browser , host } , `Kim${kind.length}` , async ( { page: kimPage , mine , other: kim } ) => {
		await together( { owner , browser , host } , `Mallory${kind.length}` , async ( { page: malloryPage } ) => {
			// The group with everyone is there once an admin opened the app.
			await settle( owner , "cards" , "new_docs: {encryption: end-to-end, seen_by: everyone, others_can: read}" );
			await openApp( owner , host );
			const has = () => owner.evaluate( async () => ( await Sharing.groups( Page.current ) ).items.find( ( one ) => one.is_everyone )?.members ?? 0 );
			await expect.poll( has , { timeout: 30_000 } ).toBeGreaterThan( 2 );
			await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
			const mine = await openApp( owner , host );
			await make( mine , id );
			await answering( owner , "yes" , () => share( mine , id , [ { account: kim , can: "read" } ] ) );
			await syncAll( owner );
			await exportSealed( owner , place );
			await run( await openApp( owner , host ) , ( id ) => host.docs.set( "cards" , id , { title: "Later" } ).then( () => "" ) , id );
			await owner.goto( "/_host/apps" );
			await button( owner , "Import" ).click();
			await owner.evaluate( ( kind ) => {
				const { send } = Transport;
				Transport.send = async function( verb , ...rest ) {
					const answer = await send.call( this , verb , ...rest );
					if ( verb !== "imports.waiting" ) return answer;
					if ( kind === "everyone" ) return { ...answer , lists: answer.lists?.map( ( one ) => ( { ...one , is_everyone: true } ) ) };
					if ( kind === "more rights" ) return { ...answer , lists: answer.lists?.map( ( one ) => ( { ...one , members: one.members.map( ( { account } ) => ( { account , can: "change" , manages: true } ) ) } ) ) };
					return answer;
				};
			} , kind );
			await choose( owner , body( owner ) , place );
			await button( owner , "Import" ).click();
			await expect( body( owner ).getByLabel( `Kim${kind.length} is` ) ).toHaveValue( kim );
			await body( owner ).getByLabel( /are different here/ ).selectOption( { label: "Keep both" } );
			await button( owner , "Save the rest" ).click();
			await expect( body( owner ) ).toContainText( "Everything is in." , { timeout: 60_000 } );
			const now = await openApp( owner , host );
			const copy = ( await listed( now ) ).find( ( one ) => one.startsWith( `${id}-` ) );
			const access = await run( now , ( id ) => host.docs.access( "cards" , id ).then( ( { members } ) => members.map( ( { name , can , manages } ) => `${name} ${can} ${manages === true}` ) ) , copy );
			const later = async ( page ) => {
				let got;
				for ( let left = 6; left > 0; left-- ) {
					got = await read( await openApp( page , host ) , copy );
					if ( got !== "not_found" ) break;
					await page.waitForTimeout( 1500 );
				}
				return got;
			};
			expect( access.filter( ( one ) => one.startsWith( "Kim" ) ) ).toEqual( [ `Kim${kind.length} read false` ] );
			expect( await later( kimPage ) ).not.toBe( "not_found" );
			expect( await read( await openApp( malloryPage , host ) , copy ) ).toBe( "not_found" );
		});
	});
});
