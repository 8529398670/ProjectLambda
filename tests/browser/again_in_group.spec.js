// Somebody who came with an invite for a group is taken out of it, and the host asks to let them in again.
import { another , expect , invite , isOpen , join , test } from "./fixtures.js";
import { syncAll } from "./forging.js";
import { make , openApp , read , run , settle } from "./share.js";
test.use( { isAlone: "again" } );
test.setTimeout( 300_000 );

for ( const isLying of [ false , true ] ) test( `taken out of a group, and the host says that they still wait: ${isLying}` , async ( { owner , browser , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const mine = await openApp( owner , host );
	const { id: group } = await run( mine , ( name ) => host.groups.create( name ) , `Family9${isLying}` );
	const link = await invite( owner , host , "user" , { groups: [ group ] } );
	await another( browser , async ( page ) => {
		await join( page , link , `Alex9${isLying}` );
		await isOpen( page );
		await openApp( owner , host );
		const members = () => owner.evaluate( async ( id ) => ( await Sharing.groupMembers( Page.current , { id } ) ).items.map( ( { account , can } ) => [ account , can ] ) , group );
		for ( let left = 20; left > 0 && ( await members() ).length < 2; left-- ) await owner.waitForTimeout( 500 );
		const before = await members();
		await openApp( page , host );
		const alex = await page.evaluate( () => Page.current.me.id );
		await owner.evaluate( ( [ id , account ] ) => Sharing.changeGroup( Page.current , { id , members: [ { account , can: null } ] } , true ) , [ group , alex ] );
		const removed = await members();
		await owner.addInitScript( ( [ isLying , id , account ] ) => {
			if ( window !== top ) return;
			addEventListener( "DOMContentLoaded" , () => {
				window.asked = [];
				window.due = 0;
				const { ask } = Transport;
				Transport.ask = async function( request , ...rest ) {
					const answer = await ask.call( this , request , ...rest );
					if ( request.verb !== "lists.due" || !answer.result ) return answer;
					window.due++;
					return isLying ? { ...answer , result: { ...answer.result , joins: [ { id , accounts: [ { account , can: "change" } ] } ] } } : answer;
				};
				const { show } = Ask;
				Ask.show = function( heading , text , ...rest ) { window.asked.push( text ); return show.call( this , heading , text , ...rest ); };
			} , { once: true } );
		} , [ isLying , group , alex ] );
		// A new page of the browser, some days later.
		const again = await openApp( owner , host );
		await owner.waitForTimeout( 5000 );
		await make( again , `secret-${isLying}` , { group } );
		await syncAll( owner );
		const after = await members();
		const theirs = await openApp( page , host );
		expect( [ before.length , removed.length , after.length ] ).toEqual( [ 2 , 1 , 1 ] );
		expect( await owner.evaluate( () => window.due ) ).toBeGreaterThan( 0 );
		// It is asked, and nobody answered yet.
		expect( await owner.evaluate( () => window.asked.length ) ).toBe( isLying ? 1 : 0 );
		expect( await read( theirs , `secret-${isLying}` ) ).toBe( "not_found" );
	});
});
