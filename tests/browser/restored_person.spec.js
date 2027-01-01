// On the page of Blake the owner presses "Bring their docs back". The host names the person of Alex.
import { another , expect , frameOf , isOpen , test } from "./fixtures.js";
import { make , openApp , read , together } from "./share.js";
import { syncAll } from "./forging.js";
test.use( { isAlone: "restored_person" } );
test.setTimeout( 240_000 );

for ( const isLying of [ false , true ] ) test( `a link that brings Blake back${isLying ? ", and the host names the person of Alex" : ""}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , `Alex${isLying}` , async ( { page: alex , theirs , other } ) => {
		await together( { owner , browser , host } , `Blake${isLying}` , async ( { mine , other: blake } ) => {
			// Only Alex has this one, and it was never shared.
			expect( await make( theirs , `alex-only-${isLying}` ) ).toBe( "" );
			await syncAll( owner );
			await owner.goto( `${host.address}/_host/account` );
			await isOpen( owner );
			const said = await owner.evaluate( async ( [ alex , blake , isLying ] ) => {
				const { send } = Transport;
				const theirs = await send.call( Transport , "everyone.look" , { account: alex } );
				Transport.send = async function( verb , input , ...rest ) {
					const answer = await send.call( this , verb , input , ...rest );
					return verb === "everyone.look" && isLying ? { ...answer , person: theirs.person } : answer;
				};
				const parts = ( await Person.show( blake ) ).filter( Boolean );
				document.body.append( ...parts.slice( 1 ) );
				const button = [ ...document.querySelectorAll( "button" ) ].find( ( one ) => one.textContent === Text.get( "person.restore" ) );
				button.click();
				await new Promise( ( done ) => { setTimeout( done , 2500 ); } );
				return { problem: document.getElementById( "problem" )?.textContent , buttons: [ ...document.querySelectorAll( "button" ) ].map( ( one ) => one.textContent.trim() ).filter( Boolean ).slice( -12 ) , fields: [ ...document.querySelectorAll( "input" ) ].map( ( one ) => one.className ) , shown: parts[ 0 ] , link: [ ...document.querySelectorAll( "input.shell-link" ) ].at( -1 )?.value , known: Boolean( await Firsts.of( "persons" , blake ) ) };
			} , [ other , blake , isLying ] );
			if ( isLying ) {
				expect( said.link ).toBeFalsy();
				expect( said.problem ).toContain( "not those of the person" );
				return;
			}
			expect( said.link ).toBeTruthy();
			await another( browser , async ( device ) => {
				await device.goto( said.link );
				await device.locator( "#sign-in-button" ).click();
				await device.locator( "#recovery-saved" ).click();
				await device.locator( "#passkey-later" ).click();
				await device.locator( ".shell-app" ).first().waitFor();
				const got = await read( await openApp( device , host ) , `alex-only-${isLying}` );
				expect( got ).toBe( "not_found" );
			});
		});
	});
});
