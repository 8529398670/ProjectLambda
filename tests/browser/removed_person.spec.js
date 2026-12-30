// The owner presses Remove on the page of Mallory. The host gives the account of Alex there.
import { expect , test } from "./fixtures.js";
import { openApp , together } from "./share.js";
import { syncAll } from "./forging.js";
test.use( { isAlone: "removed_person" } );
test.setTimeout( 240_000 );

for ( const isLying of [ false , true ] ) test( `removing Mallory${isLying ? ", and the host mixes up two people" : ""}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , `Alex${isLying}` , async ( { other: alex } ) => {
		await together( { owner , browser , host } , `Mallory${isLying}` , async ( { other: mallory } ) => {
			await openApp( owner , host );
			await syncAll( owner );
			await owner.evaluate( () => Sharing.keepUp( Page.current ) );
			const said = await owner.evaluate( async ( [ alex , mallory , isLying ] ) => {
				const { send } = Transport;
				Transport.send = async function( verb , input , ...rest ) {
					if ( verb === "members.remove" ) return { left: 0 };
					const answer = await send.call( this , verb , input , ...rest );
					if ( verb === "members.look" && isLying ) return { ...answer , id: alex , places: [ { ...answer.places[ 0 ] , account: alex } ] };
					return answer;
				};
				Manage.leave = () => {};
				let card;
				try { card = ( await Person.show( mallory ) ).filter( Boolean ); } catch ( error ) { return { code: error.code , removed: await Firsts.removed( [ alex , mallory ] ) }; } finally { if ( isLying ) Transport.send = send; }
				document.body.append( card.at( -1 ) );
				const button = card.at( -1 ).querySelector( "button" );
				button.click();
				button.click();
				await new Promise( ( done ) => { setTimeout( done , 1000 ); } );
				Transport.send = send;
				return { shown: card[ 0 ] , removed: ( await Firsts.removed( [ alex , mallory ] ) ).map( ( id ) => id === alex ? "Alex" : "Mallory" ) };
			} , [ alex , mallory , isLying ] );
			if ( isLying ) expect( said ).toEqual( { code: "bad_doc" , removed: [] } );
			else expect( said.removed ).toEqual( [ "Mallory" ] );
		});
	});
});
