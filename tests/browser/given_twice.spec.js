// A page names the action of a gift after the account of somebody else, and then shares with them.
import { another , expect , invite , isOpen , join , test } from "./fixtures.js";
import { answering , make , openApp , read , run , share , together } from "./share.js";

test.use( { isAlone: "given_twice" } );
test.setTimeout( 200_000 );

for ( const isForged of [ false , true ] ) test( `a gift with an action named after another account: ${isForged}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , `Bob${isForged}` , async ( { other: bob } ) => {
		const link = await invite( owner , host );
		await another( browser , async ( page ) => {
			await join( page , link , `Mallory${isForged}` );
			await isOpen( page );
			await owner.evaluate( () => Letting.vouch() );
			const theirs = await openApp( page , host );
			const mallory = await page.evaluate( () => Page.current.me.id );
			const mine = await openApp( owner , host );
			for ( const id of [ "gift" , "secret" ] ) await make( mine , `${id}${isForged}` );
			// Only what the page itself can do: it changes what the library sends.
			await mine.evaluate( ( [ isForged , mallory ] ) => {
				const { postMessage } = MessagePort.prototype;
				MessagePort.prototype.postMessage = function( message , ...rest ) {
					if ( isForged && message?.verb === "docs.give" ) message.part_of = mallory;
					return postMessage.call( this , message , ...rest );
				};
			} , [ isForged , mallory ] );
			const gave = await answering( owner , "yes" , () => run( mine , ( id , to ) => host.docs.give( "cards" , id , to ).then( () => "" ) , `gift${isForged}` , bob ) );
			expect( gave ).toEqual( "" );
			let isDone = false;
			const done = share( mine , `secret${isForged}` , [ { account: mallory , can: "change" } ] ).then( ( result ) => { isDone = true; return result; } );
			await expect.poll( async () => isDone || await owner.locator( "#ask-yes" ).isVisible() ).toBe( true );
			const wasAsked = !isDone;
			if ( wasAsked ) await owner.locator( "#ask-no" ).click();
			await done;
			expect( wasAsked ).toBe( true );
			expect( await read( theirs , `secret${isForged}` ) ).toBe( "not_found" );
		});
	});
});
