// Somebody's removed device vouches for a made-up person. The host shows an old, shorter set of
// texts of the voucher: that is noticed, but only after what the old key vouched for has counted.
import { expect , test } from "./fixtures.js";
import { answering , make , openApp , read , share , together } from "./share.js";
import { capture , removeDevice , syncAll , watch } from "./forging.js";
test.use( { isAlone: "removed_voucher" } );
test.setTimeout( 240_000 );

for ( const isHiding of [ false , true ] ) test( `a member's removed device vouches for a made-up person${isHiding ? ", and the host leaves out the member's newest text" : ""}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		const id = `told-${isHiding}`;
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "change" } ] ) );
		await read( await openApp( page , host ) , id );
		const old = await capture( page , id );
		await removeDevice( page );
		await openApp( page , host );
		// The owner's browser sees the newest key of Alex, and keeps that.
		await openApp( owner , host );
		await syncAll( owner );
		const before = await owner.evaluate( async ( other ) => {
			const one = ( await Trust.of( Page.current.me.id , ( verb , input ) => Docs.ask( Page.current , verb , input ) , [ other ] ) ).get( other );
			await new Promise( ( resolve ) => { setTimeout( resolve , 800 ); } );
			return { state: one.state , newest: one.newest , kept: ( await Store.kept( "people" , one.person ) ).last };
		} , other );
		// A new tab.
		await openApp( owner , host );
		await watch( owner );
		const said = await owner.evaluate( async ( [ old , other , isHiding ] ) => {
			const me = Page.current.me.id;
			const [ person , account , secret , own ] = [ Transport.newId() , Transport.newId() , Crypt.random( 32 ) , Crypt.random( 32 ) ];
			const first = await PersonKey.make( person , 1 , secret );
			const pair = Crypt.boxPair( Crypt.subkey( own , "account.box" ) );
			const text = JSON.stringify( { account , number: 1 , box: Crypt.base64( pair.publicKey ) , sign: Crypt.base64( ( await Crypt.signer( Crypt.subkey( own , "account.sign" ) ) ).publicKey ) } );
			const signature = Crypt.base64( await Crypt.sign( ( await Owner.signer( secret ) ).key , "account.public" , [ text ] ) );
			const hash = Crypt.hashText( first.text );
			const { key } = await Crypt.signer( Crypt.subkey( Crypt.fromBase64( old.own ) , "account.sign" ) );
			const known = [ { account: other , number: old.number , hash , signature: Crypt.base64( await Crypt.sign( key , "person.known" , [ person , Crypt.fromBase64( hash ) ] ) ) } ];
			const mallory = { account , person , is_owner: false , texts: [ first ] , keys: [ { text , signature } ] , known };
			const id = Crypt.listFor( "list.everyone" , [ Page.current.instance.id ] );
			const { ask } = Docs;
			let got = null;
			const saved = [];
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "lists.save" ) { saved.push( JSON.parse( input.text ).id === id ? "everyone" : "other" ); if ( JSON.parse( input.text ).id === id ) got = input; throw new HostError( 400 , { code: "caught" , message: "" , source: "host" } ); }
				if ( verb === "people.keys" ) {
					const answer = await ask.call( this , page , verb , { ...input , accounts: input.accounts.filter( ( one ) => one !== account ) } , ...rest );
					// Alex, as they were before the device was removed.
					if ( isHiding ) for ( const item of answer.items ) if ( item.account === other ) {
						item.texts = item.texts.filter( ( { text } ) => JSON.parse( text ).number <= old.number );
						item.keys = item.keys.filter( ( { text } ) => JSON.parse( text ).number <= old.number );
					}
					return { ...answer , items: [ ...answer.items , ...input.accounts.includes( account ) ? [ mallory ] : [] ] };
				}
				const answer = await ask.call( this , page , verb , input , ...rest );
				return verb === "lists.due" ? { ...answer , everyone: { id , accounts: [ { account: me , can: "change" , manages: true } , { account , can: "read" , manages: false } ] } } : answer;
			};
			Trust.accounts.clear();
			Trust.seen.clear();
			await Sharing.keepUp( Page.current );
			Docs.ask = ask;
			const said = { asked: window.asked , mallory: Trust.accounts.get( `${me} ${account}` )?.state , alex: Trust.accounts.get( `${me} ${other}` )?.state , saved };
			if ( !got ) return said;
			const list = JSON.parse( got.text );
			said.isMember = list.members.some( ( one ) => one.account === account );
			const mine = got.keys.find( ( { member } ) => member === account );
			if ( mine ) {
				const opened = Crypt.openBox( pair , "list.key" , [ id , list.secret.number , account ] , Crypt.fromBase64( mine.key ) );
				said.hasSecretOfEveryone = Crypt.base64( Crypt.subkey( opened , "list.check" ) ) === list.secret.check;
			}
			return said;
		} , [ old , other , isHiding ] );
		expect( [ said.mallory , said.isMember ?? false , said.hasSecretOfEveryone ?? false ] ).toEqual( [ "new" , false , false ] );
	});
});
