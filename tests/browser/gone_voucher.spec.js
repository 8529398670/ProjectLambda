// Somebody whom the owner removed in this browser vouches for a made-up person, with their newest key.
import { expect , test } from "./fixtures.js";
import { answering , make , openApp , read , share , together } from "./share.js";
import { capture , syncAll , watch } from "./forging.js";
test.use( { isAlone: "gone_voucher" } );
test.setTimeout( 240_000 );

for ( const isHiding of [ false ] ) test( "a removed member vouches for a made-up person" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		const id = `told-${isHiding}`;
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "change" } ] ) );
		await read( await openApp( page , host ) , id );
		const old = await capture( page , id );
		// The owner's browser sees the newest key of Alex, and keeps that.
		await openApp( owner , host );
		await syncAll( owner );
		const before = await owner.evaluate( async ( other ) => {
			const one = ( await Trust.of( Page.current.me.id , ( verb , input ) => Docs.ask( Page.current , verb , input ) , [ other ] ) ).get( other );
			await new Promise( ( resolve ) => { setTimeout( resolve , 800 ); } );
			return { state: one.state , newest: one.newest , kept: ( await Store.kept( "people" , one.person ) ).last };
		} , other );
		const item = await owner.evaluate( async ( other ) => ( await Docs.ask( Page.current , "people.keys" , { accounts: [ other ] } ) ).items[ 0 ] , other );
		// What the button Remove does.
		await owner.evaluate( async ( account ) => {
			await Transport.send( "members.remove" , { account , everywhere: true } );
			await Firsts.remove( [ account ] );
		} , other );
		// A new tab.
		await openApp( owner , host );
		await watch( owner );
		const said = await owner.evaluate( async ( [ old , other , item ] ) => {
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
					const answer = await ask.call( this , page , verb , { ...input , accounts: input.accounts.filter( ( one ) => ![ account , other ].includes( one ) ) } , ...rest );
					if ( input.accounts.includes( other ) ) answer.items.push( item );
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
		} , [ old , other , item ] );
		expect( [ said.mallory , said.isMember ?? false , said.hasSecretOfEveryone ?? false ] ).toEqual( [ "new" , false , false ] );
	});
});
