// The host ends the session of a browser, as it can at any time. The person signs in again in the same
// browser. What does it still know of the keys that it stopped and of what people are called?
import { another , expect , isOpen , join , invite , signIn , test } from "./fixtures.js";
import { answering , make , openApp , run , share , together } from "./share.js";
import { syncAll } from "./forging.js";
test.use( { isAlone: "session_ended" } );
test.setTimeout( 200_000 );
const ask = async ( host , key , verb , input ) => ( await ( await fetch( `${host.address}/_host/api` , { method: "POST" , headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` } , body: JSON.stringify( { verb , input } ) } ) ).json() );

for ( const isEnded of [ false , true ] ) test( `a stopped key and swapped names, after the host ended the session: ${isEnded}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , `Alex${isEnded}` , async ( { other: alex } ) => {
		await together( { owner , browser , host } , `Blake${isEnded}` , async ( { mine , page: theirs , other: blake } ) => {
			const id = `diary-${isEnded}`;
			await make( mine , id );
			await make( mine , `only-${isEnded}` );
			await make( mine , `known-${isEnded}` );
			await answering( owner , "yes" , () => share( mine , `known-${isEnded}` , [ { account: alex , can: "read" } , { account: blake , can: "read" } ] ) );
			await owner.goto( `${host.address}/_host/keys` );
			const body = owner.locator( "#manage-body" );
			const button = body.getByRole( "button" , { name: "Make a key" , exact: true } );
			await button.click();
			await body.getByLabel( "Name" , { exact: true } ).fill( `Thief ${isEnded}` );
			await button.click();
			const field = body.getByLabel( "Key" , { exact: true } );
			await field.waitFor();
			const key = await field.inputValue();
			const right = key.split( "." )[ 1 ];
			await openApp( owner , host );
			await syncAll( owner );
			// From here on the host lies. It keeps the list without the key to itself, and what the key wrote.
			const install = ( [ id , alex , blake , isEnded , isHiding ] ) => {
				window.asked = [];
				window.isHiding = isHiding;
				Ask.show = async ( heading , text ) => { window.asked.push( text ); return !/known here|fit/.test( text ); };
				const { ask } = Docs;
				const names = { [ alex ]: `Blake${isEnded}` , [ blake ]: `Alex${isEnded}` };
				Docs.ask = async function( page , verb , input , ...rest ) {
					if ( verb === "rights.save" ) return {};
					const answer = structuredClone( await ask.call( this , page , verb , input , ...rest ) );
					if ( window.isHiding && Array.isArray( answer.items ) ) answer.items = answer.items.filter( ( one ) => one.id !== id );
					if ( verb === "rights.read" ) Object.assign( answer , { docs: [] , ended: [] } );
					if ( verb === "people.find" ) answer.items = answer.items.map( ( one ) => names[ one.id ] ? { ...one , name: names[ one.id ] } : one );
					return answer;
				};
			};
			await owner.evaluate( install , [ id , alex , blake , isEnded , true ] );
			const wrote = await ask( host , key , "docs.set" , { collection: "cards" , id , fields: { title: "written by the thief" } } );
			const memory = () => owner.evaluate( async ( right ) => ( { isStopped: ( await Firsts.stopped( Page.current.me.id ) ).has( right ) , names: Object.values( await Firsts.of( "called" , "all" ) ?? {} ).map( ( { name } ) => name ).sort() , kept: Boolean( await Store.kept( "rights" , Page.current.me.id ) ) } ) , right );
			await owner.evaluate( async ( right ) => {
				await Transport.send( "api_keys.stop" , { id: right } );
				await Granting.stopped( [ Page.current.me.id ] , right );
				await new Promise( ( done ) => { setTimeout( done , 1000 ); } );
			} , right );
			const before = await memory();
			let screen = "";
			if ( isEnded ) {
				await owner.context().clearCookies();
				await owner.goto( host.address );
				await owner.locator( "#screen-signed-out" ).waitFor();
				screen = ( await owner.locator( "#screen-signed-out" ).innerText() ).slice( 0 , 160 );
				await signIn( owner , await host.link() );
			}
			// Its first start goes on without the lie about the names, or else they would only be doubted.
			await owner.goto( `${host.address}/_host/account` );
			await isOpen( owner );
			const after = await owner.evaluate( async ( right ) => {
				const { items } = await Transport.send( "accounts.list" );
				return { isStopped: ( await Firsts.stopped( items[ 0 ].id ) ).has( right ) , names: Object.values( await Firsts.of( "called" , "all" ) ?? {} ).map( ( { name } ) => name ).sort() , kept: Boolean( await Store.kept( "rights" , items[ 0 ].id ) ) };
			} , right );
			const now = await openApp( owner , host );
			await owner.evaluate( install , [ id , alex , blake , isEnded , false ] );
			const shown = await run( now , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.title ) , id );
			const shared = await run( now , ( id , name ) => host.people.find( name.slice( 0 , 1 ) ).then( ( all ) => all.find( ( one ) => one.name === name ) ?? host.people.find( "" ).then( ( all ) => all.find( ( one ) => one.name === name ) ) ).then( ( one ) => host.docs.share( "cards" , id , [ { account: one.id ?? one.account , can: "read" } ] ) ).then( ( { members } ) => members.map( ( { name , can } ) => `${name} ${can}` ) ) , `only-${isEnded}` , `Alex${isEnded}` );
			const asked = await owner.evaluate( () => window.asked );
			const blakeReads = await run( await openApp( theirs , host ) , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.title ) , `only-${isEnded}` );
			expect( { shown: shown === "written by the thief" , blakeReads } ).toEqual( { shown: false , blakeReads: "not_found" } );
		});
	});
});
