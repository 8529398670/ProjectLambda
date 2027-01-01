// Joining with an invite. The browser makes the person, their account and all of their keys, and
// the host takes all of it at once. The recovery key and a passkey come next, and can wait.
const Joining = {
	link: null,
	// What the owner says about their key, as the link and the host together say it.
	owner: null,
	// What was sent to join, until this browser has the answer and the keys. Then the same can go again.
	sent: null,

	start() {
		document.getElementById( "join-form" ).addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			Screen.busy( event.target.querySelector( "button" ) , () => this.press() );
		});
		document.getElementById( "return-form" ).addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			Screen.busy( event.target.querySelector( "button" ) , () => this.ifWorks( () => this.comeBack() ) );
		});
		const own = document.getElementById( "join-with" );
		own.addEventListener( "click" , () => Screen.busy( own , () => this.ifWorks( () => this.accept() ) ) );
		document.getElementById( "recovery-later" ).addEventListener( "click" , () => this.showPasskey() );
	},

	// ask finds out where an invite leads, and uses nothing up.
	async ask( link ) {
		Transport.expect( link.host );
		const found = await Transport.send( "invites.look" , { invite: link.invite } );
		this.owner = await Owner.believe( () => OwnerKey.follow( found.owner_texts , link.owner ) );
		this.link = link;
		return found;
	},

	// ifWorks does something with an invite, or says that it does not work any more.
	async ifWorks( work ) {
		try {
			return await work();
		} catch ( error ) {
			if ( error.code !== "not_found" ) throw error;
			await SignIn.bad( "join.bad_link" );
			return null;
		}
	},

	async look( link ) {
		// It is not known whether the host took what was sent, so the same can go again.
		if ( this.isSent( link ) ) return Screen.show( "join" );
		this.sent = null;
		this.holdForm();
		const found = await this.ifWorks( () => this.ask( link ) );
		if ( !found ) return;
		// Whoever came with a group link and has a PIN can come back with it, also when it is full.
		document.getElementById( "join-pin-field" ).hidden = document.getElementById( "join-return" ).hidden = !found.is_group;
		document.getElementById( "join-return" ).open = found.is_full;
		document.getElementById( "join-form" ).hidden = found.is_full;
		document.getElementById( "join-heading" ).textContent = Text.get( "join.heading" , { instance: found.instance } );
		document.getElementById( "join-body" ).textContent = found.by ? Text.get( "join.body_by" , { name: found.by } ) : Text.get( "join.body" );
		if ( found.is_full ) document.getElementById( "join-body" ).textContent = Text.get( "join.full" );
		const other = document.getElementById( "join-switch" );
		other.hidden = !found.signed_in_as;
		other.textContent = found.signed_in_as ? Text.get( "join.switch" , { name: found.signed_in_as } ) : "";
		const isThere = found.signed_in_as && found.is_there;
		document.getElementById( "join-there" ).textContent = isThere ? Text.get( "join.there" , { name: found.signed_in_as , instance: found.instance } ) : "";
		document.getElementById( "join-there" ).hidden = !isThere;
		document.getElementById( "join-own" ).hidden = !found.signed_in_as || isThere || found.is_full;
		document.getElementById( "join-with" ).textContent = Text.get( "join.with" , { name: found.signed_in_as ?? "" } );
		const name = document.getElementById( "join-name" );
		name.value = found.name ?? "";
		Screen.show( "join" );
		const first = found.is_full ? "return-name" : document.getElementById( "join-own" ).hidden ? "join-name" : "join-with";
		document.getElementById( first ).focus();
	},

	async press() {
		try {
			const isIn = await this.ifWorks( () => this.join( document.getElementById( "join-name" ).value , document.getElementById( "join-pin" ).value ) );
			if ( isIn ) this.showRecovery();
		} catch ( error ) {
			// The owner has another key since this was opened.
			if ( error.code === "changed" ) await this.ask( this.link );
			throw error;
		}
	},

	async join( name , pin = "" ) {
		this.sent ??= await this.prepare( name , pin );
		const { input , version , secret , next } = this.sent;
		try {
			await Transport.send( "invites.join" , input );
		} catch ( error ) {
			// The host said no, and so nobody has joined.
			if ( !Away.isLost( error ) ) this.sent = null;
			this.holdForm();
			throw error;
		}
		this.holdForm();
		Device.nextName = next;
		await Device.keep( Transport.hostKey() );
		Object.assign( this , { link: null , sent: null } );
		try {
			await Device.remember( version );
			Owner.accept( version , secret );
			await Transport.restart();
		} catch ( error ) {
			// They have joined, and nothing on this screen works any more.
			console.error( error );
			location.replace( "/" );
			return null;
		}
		return input.person;
	},

	// holdForm keeps the name and the PIN as they were sent. The host can have them already, and it takes no
	// others from whoever sends the same again.
	holdForm() {
		for ( const id of [ "join-name" , "join-pin" ] ) document.getElementById( id ).readOnly = Boolean( this.sent );
	},

	// isSent says whether this invite was sent to join, without an answer so far.
	isSent( link ) {
		return Boolean( this.sent ) && this.sent.input.invite === link?.invite;
	},

	async prepare( name , pin ) {
		const { invite , key } = this.link;
		const [ person , session , account ] = [ Transport.newId() , Transport.newId() , Transport.newId() ];
		const device = await Device.make();
		const owner = { number: this.owner.number , hash: this.owner.hash };
		const { change , version , secret } = await Owner.first( [ await Owner.thisDevice( session , "next" ) ] , [ account ] , { person , owner } );
		const wrap = OwnerKey.wrap( this.owner , person , 1 , secret );
		const public_text = await PersonKey.make( person , 1 , secret );
		const proof = key && Crypt.base64( this.proof( Crypt.fromBase64( key ) , invite.split( "." )[ 1 ] , person , version.hash ) );
		return { next: Device.nextName , input: { invite , name , person , session , device , ...change , wrap , public_text , ...proof && { proof } , ...pin && { pin } } , version , secret };
	},

	// comeBack signs in somebody who came with this link before and set a PIN.
	async comeBack() {
		const [ name , pin ] = [ "return-name" , "return-pin" ].map( ( id ) => document.getElementById( id ) );
		// The keys that were sent to join stay, because the same can go again.
		if ( Device.nextName === this.sent?.next ) Device.nextName = null;
		const input = { invite: this.link.invite , name: name.value , pin: pin.value , device: await Device.make() };
		pin.value = "";
		const used = await Second.send( "invites.return" , input );
		if ( !used ) return;
		this.link = null;
		await Device.keep( Transport.hostKey() );
		await SignIn.go( used.next );
	},

	// accept gives the person who is signed in here an account in the instance. Their keys and
	// devices stay as they are.
	async accept() {
		const { invite } = this.link;
		await InstanceList.withKeys( ( keys ) => Transport.send( "invites.accept" , { invite , ...keys } ) );
		this.link = null;
		location.replace( "/" );
	},

	proof( key , invite , person , first ) {
		return Crypt.proof( key , "invite.proof" , [ invite , person , Crypt.fromBase64( first ) ] );
	},

	// showRecovery is also for somebody whom a link of the owner brought back. It can wait only if
	// the owner can help somebody who has no such key.
	async showRecovery() {
		const secret = Crypt.random( 32 );
		const isHelped = await OwnerKey.helps();
		Recovery.show( secret , async () => {
			await Owner.replaceRecovery( secret );
			this.showPasskey();
		} , { canWait: isHelped , isHelped } );
	},

	showPasskey() {
		if ( !Passkey.isPossible() ) return location.replace( "/" );
		Screen.show( "passkey" );
		Passkey.show( document.getElementById( "passkey-setup" ) , () => location.replace( "/" ) );
	},
};

// Who gets in: invites, vouching for whoever came with one, and links that bring somebody back.
const Letting = {
	// invite makes a link for the instance of one of one's own accounts. Its key stays with
	// whoever makes it, for vouching later. `more` is what else the host is told, such as for how
	// many it is.
	async invite( account , role = "user" , more = {} ) {
		const hash = await this.ownerHash();
		const { newest , all } = await Keys.of( account );
		const [ id , key ] = [ Transport.newId() , Crypt.random( 32 ) ];
		// The groups are in it too, and whether somebody can change something in them, so that the host
		// cannot say something else later.
		const inside = Uint8Array.from( [ key , ...( more.groups ?? [] ).map( ( group ) => Crypt.uuid( group ) ) , [ role === "viewer" ? 0 : 1 ] ].flatMap( ( part ) => [ ...part ] ) );
		const sealed = Crypt.seal( Crypt.subkey( all.get( newest ).own , "account.invites" ) , "invite.key" , [ id ] , inside );
		await Firsts.keep( "invites" , id , Crypt.hashText( Crypt.base64( sealed ) ) );
		const made = await Transport.send( "invites.make" , { ...more , id , account , role , number: newest , key: Crypt.base64( sealed ) } );
		// For Copies.keepUp, which has the docs of somebody copied for whoever comes with it.
		if ( more.like?.docs ) await Store.keep( "given" , `like ${id}` , more.like.account );
		return { ...made , link: SignIn.write( location.origin , made.link , Crypt.base64( key ) , { owner: hash , name: "invite" } ) };
	},

	// ownerHash is what a new browser knows the owner by. The host is not asked for it.
	async ownerHash() {
		await Owner.open();
		await OwnerKey.keepUp( await Owner.catchUp() );
		const { list } = Owner.version;
		const hash = list.person ? list.owner.hash : OwnerKey.own( ( await Owner.catchUp() ).owner_texts , Owner.version , Owner.secret )?.hash;
		if ( !hash ) throw Owner.wrong();
		return hash;
	},

	// vouch looks at everybody who came with an invite of this person. The host never had the key
	// in the link, so it cannot have made the proof for a list of its own. It gives the names of
	// those whose keys are not theirs.
	async vouch() {
		const { items } = await Transport.send( "invites.waiting" );
		const wrong = [];
		for ( const { person , name , first , first_list , public_texts , proof , invite , account , number , key } of items ) {
			const { newest , all } = await Keys.of( account );
			let [ isRight , groups , can ] = [ false , [] , "read" ];
			try {
				const inside = Crypt.open( Crypt.subkey( all.get( number ).own , "account.invites" ) , "invite.key" , [ invite ] , Crypt.fromBase64( key ) );
				isRight = Crypt.base64( Joining.proof( inside.slice( 0 , 32 ) , invite , person , first ) ) === proof;
				can = inside.length % 16 === 1 && inside.at( -1 ) === 1 ? "change" : "read";
				groups = Array.from( { length: Math.floor( ( inside.length - 32 ) / 16 ) } , ( _ , at ) => Crypt.uuidText( inside.slice( 32 + at * 16 , 48 + at * 16 ) ) );
			} catch ( error ) {
				console.error( error );
			}
			if ( !isRight ) {
				wrong.push( name );
				continue;
			}
			// A device that was removed has the older keys, and can have made the invite with one of them.
			if ( number !== newest && !await this.isRight( invite , key , person , name ) ) continue;
			const signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , "person.voucher" , [ person , Crypt.fromBase64( first ) ] ) );
			// For Sharing.welcome, in this browser. Any other one of this person asks.
			if ( groups.length > 0 ) await Store.keep( "joins" , `${account} ${person}` , { groups , can } );
			const like = await Store.kept( "given" , `like ${invite}` );
			if ( like ) await Store.keep( "given" , `like ${person}` , like );
			await Transport.send( "person.vouch" , { person , account , number: newest , signature } );
			const hash = this.firstText( person , first , first_list , public_texts );
			if ( hash ) await this.trust( person , account , hash );
		}
		return wrong;
	},

	// isRight says whether an invite from before the newest key counts: one that this browser made, or that
	// the person says is theirs. A no holds, but only one that they gave.
	async isRight( invite , key , person , name ) {
		if ( await Firsts.of( "invites" , invite ) === Crypt.hashText( key ) ) return true;
		const place = `invite ${invite} ${person}`;
		if ( await Firsts.of( "refused" , place ) ) return false;
		const isYes = await Ask.show( Text.get( "home.older_invite_heading" ) , Text.get( "home.older_invite" , { name } ) , Text.get( "home.older_invite_yes" ) , Text.get( "ask.no" ) );
		if ( isYes ) await Firsts.keep( "invites" , invite , Crypt.hashText( key ) );
		else if ( isYes === false ) await Firsts.keep( "refused" , place , true );
		return isYes === true;
	},

	// firstText gives the hash of the first text about somebody's key, if it says the same as their
	// first list, which the proof is about.
	firstText( person , first , list , [ text ] ) {
		if ( !text || Crypt.hashText( list ) !== first ) return null;
		const [ known , said ] = [ JSON.parse( list ) , JSON.parse( text.text ) ];
		const isRight = [ known , said ].every( ( one ) => one.person === person ) && said.number === known.key_number && said.sign === known.sign && said.previous === null;
		return isRight ? Crypt.hashText( text.text ) : null;
	},

	// trust signs with an account that this is the person's key, for everybody who trusts the
	// account.
	async trust( person , account , hash ) {
		const { newest , all } = await Keys.of( account );
		const signature = Crypt.base64( await Crypt.sign( all.get( newest ).signer , "person.known" , [ person , Crypt.fromBase64( hash ) ] ) );
		await Firsts.keep( "own_known" , `${account} ${person}` , hash );
		await Transport.send( "people.trust" , { person , account , number: newest , hash , signature } );
	},

	async show() {
		const [ names , line ] = [ await this.vouch() , document.getElementById( "home-wrong" ) ];
		line.hidden = names.length === 0;
		line.textContent = line.hidden ? "" : Text.get( "home.wrong_keys" , { names: names.join( ", " ) } );
	},

	// restore makes a link for somebody who has lost every way in. Only the owner can do it.
	async restore( person ) {
		const owner = await this.ownerHash();
		const { versions , wrap } = await Transport.send( "restores.read" , { person } );
		if ( !wrap ) throw new HostError( 0 , { code: "no_restore" , message: Text.get( "errors.no_restore" ) , source: "browser" } );
		return Owner.believe( async () => {
			const version = await Owner.follow( versions , { number: 1 , hash: Crypt.hashText( versions[ 0 ].text ) } );
			if ( version.list.person !== person ) throw Owner.wrong();
			const secret = OwnerKey.unwrap( Owner.secret , person , wrap );
			await Owner.checkSecret( version , secret );
			const { id , key , sealed } = Owner.sealForLink( version , secret );
			Crypt.wipe( secret );
			const ends = Math.floor( Date.now() / 1000 ) + 24 * 60 * 60;
			const { key: signer } = await Owner.signer( Owner.secret );
			const signature = Crypt.base64( await Crypt.sign( signer , "person.restore" , [ person , id , Crypt.hash( null , sealed ) , ends ] ) );
			const made = await Transport.send( "restores.make" , { person , id , key: Crypt.base64( sealed ) , ends , signature } );
			return { ...made , link: SignIn.write( location.origin , made.link , Crypt.base64( key ) , { owner } ) };
		});
	},
};
