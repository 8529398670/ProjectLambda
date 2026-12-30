// While a question about a name is open, the host gives that person another name.
import { expect , frameOf , test } from "./fixtures.js";
import { answering , make , openApp , run , share , together } from "./share.js";
import { syncAll } from "./forging.js";
test.use( { isAlone: "name_race" } );
test.setTimeout( 300_000 );

for ( const isLying of [ false , true ] ) test( `a yes to one name, and the host lies: ${isLying}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , `Alex${isLying}` , async ( { other: alex } ) => {
		await together( { owner , browser , host } , `Blake${isLying}` , async ( { page: theirs , mine , other: blake } ) => {
			await make( mine , `known-${isLying}` );
			await answering( owner , "yes" , () => share( mine , `known-${isLying}` , [ { account: alex , can: "read" } , { account: blake , can: "read" } ] ) );
			const again = await openApp( owner , host );
			await syncAll( owner );
			for ( const id of [ "first" , "second" ] ) await make( again , `${id}-${isLying}` );
			await owner.evaluate( ( [ alex , blake , isLying ] ) => {
				window.asked = [];
				// The host lets Blake be called Robert, which is plausible. During the question it says Alex.
				window.names = { [ blake ]: "Robert" };
				Ask.show = async ( heading , text ) => {
					window.asked.push( text );
					if ( /known here as/.test( text ) && !/Robert/.test( text ) ) return false;
					if ( /Robert/.test( text ) && isLying ) {
						window.names = { [ blake ]: `Alex${isLying}` , [ alex ]: "Alexander" };
						await new Promise( ( done ) => { setTimeout( done , 3000 ); } );
					}
					return true;
				};
				const { ask } = Docs;
				Docs.ask = async function( page , verb , input , ...rest ) {
					const answer = await ask.call( this , page , verb , input , ...rest );
					if ( verb !== "people.find" ) return answer;
					return { ...answer , items: answer.items.map( ( one ) => window.names[ one.id ] ? { ...one , name: window.names[ one.id ] } : one ) };
				};
			} , [ alex , blake , isLying ] );
			// An honest page with a list of people that it reads again now and then.
			await again.evaluate( () => { window.timer = setInterval( () => { host.people.find( "" ).catch( () => {} ); } , 500 ); } );
			await owner.waitForTimeout( 1000 );
			const one = await share( again , `first-${isLying}` , [ { account: blake , can: "read" } ] );
			await owner.waitForTimeout( 1000 );
			const before = await owner.evaluate( () => window.asked.length );
			// Now the person wants to share with Alex, and takes whoever the page shows with that name.
			const two = await run( again , ( id , name ) => host.people.find( "" ).then( ( all ) => all.find( ( one ) => one.name === name ) ).then( ( one ) => one ? host.docs.share( "cards" , id , [ { account: one.id ?? one.account , can: "read" } ] ).then( ( { members } ) => members.map( ( { name , can } ) => `${name} ${can}` ) ) : "nobody" ) , `second-${isLying}` , `Alex${isLying}` );
			await again.evaluate( () => clearInterval( window.timer ) );
			const asked = await owner.evaluate( () => window.asked );
			const reads = await run( await openApp( theirs , host ) , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.title ) , `second-${isLying}` );
			expect( reads ).toBe( "not_found" );
		});
	});
});
