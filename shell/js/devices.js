// The devices part of My account: the browsers that are signed in, and the passkeys and
// the recovery key, which this browser knows from the owner's list.
const Devices = {
	// How long a button waits for the second press.
	SURE: 5000,

	// What the host last said.
	shown: [],

	start() {
		this.onSecondPress( document.getElementById( "devices-others" ) , "devices.others" , () => this.end( { others: true } ) );
	},

	async show() {
		const [ { devices: said } , second ] = await Promise.all( [ Transport.send( "devices.list" ) , Transport.send( "second.look" ) ] );
		Second.showAccount( second );
		if ( Owner.isOpen ) await Owner.catchUp().catch( ( error ) => console.error( error ) );
		const isOwn = await Owner.own();
		// What the owner's devices signed counts more than what the host says. It could give the
		// name of one device to another, and the wrong one would be removed.
		const devices = said.map( ( device ) => {
			const holder = this.holder( device.id );
			return holder ? { ...device , name: holder.name , signed_in_at: holder.added , opens_docs: true , site: undefined , is_this: isOwn( holder ) } : device;
		});
		// Also a device that the host does not name, because it can open docs all the same.
		const keys = Owner.isOpen ? Owner.version.list.holders.filter( ( { id , kind } ) => kind !== "device" || !devices.some( ( device ) => device.id === id ) ) : [];
		this.shown = devices;
		document.getElementById( "devices-list" ).replaceChildren( ...devices.map( ( device ) => this.device( device ) ) , ...keys.map( ( key ) => this.key( key ) ) , ...second.passkeys.map( ( key ) => this.simple( key ) ) );
		document.getElementById( "devices-others" ).hidden = devices.length + keys.filter( ( { kind } ) => kind === "device" ).length < 2;
		document.getElementById( "account-devices" ).hidden = false;
	},

	holder( id ) {
		return Owner.isOpen ? Owner.version.list.holders.find( ( holder ) => holder.id === id ) : undefined;
	},

	time( text ) {
		return new Date( text ).toLocaleString( [] , { dateStyle: "medium" , timeStyle: "short" } );
	},

	device( { id , name , signed_in_at , used_at , opens_docs , is_this , site , sites = [] } ) {
		const details = [ is_this ? Text.get( "devices.this" ) : Text.get( "devices.used" , { time: this.time( used_at ) } ) ];
		details.push( Text.get( "devices.signed_in" , { time: this.time( signed_in_at ) } ) );
		if ( site ) details.push( Text.get( "devices.only" , { name: Account.nameAt( site ) } ) );
		if ( sites.length > 0 ) details.push( Text.get( "devices.also" , { names: sites.map( ( one ) => Account.nameAt( one ) ).join( ", " ) } ) );
		if ( !opens_docs && !site ) details.push( Text.get( "devices.closed" ) );
		const button = is_this ? null : this.button( "devices.remove" , () => this.end( { id } ) );
		return this.row( /iPhone|iPad|Android/.test( name ) ? "bi-phone" : "bi-laptop" , name ?? Text.get( "device.unknown" ) , details , button );
	},

	key( { id , kind , name , added } ) {
		const details = [ Text.get( "devices.added" , { time: this.time( added ) } ) ];
		if ( kind !== "recovery" ) {
			return this.row( kind === "passkey" ? "bi-fingerprint" : "bi-laptop" , name , details , this.button( "devices.remove" , async () => {
				await Owner.renew( ( holder ) => holder.id === id );
				await this.showAgain();
			}));
		}
		const button = this.newButton( "devices.replace" );
		button.addEventListener( "click" , () => this.replaceRecovery() );
		return this.row( "bi-life-preserver" , name , details , button );
	},

	// showAgain comes after a passkey is gone. If it was the last one that counted and one is
	// needed, nothing else opens before there is another way.
	async showAgain() {
		const { is_missing } = await Transport.send( "second.look" );
		return is_missing ? Shell.open() : this.show();
	},

	// simple is a passkey that signs in and opens no docs.
	simple( { id , name , added_at , used_at } ) {
		const details = [ Text.get( "devices.added" , { time: this.time( added_at ) } ) , used_at && Text.get( "devices.used" , { time: this.time( used_at ) } ) , Text.get( "devices.closed" ) ];
		return this.row( "bi-fingerprint" , name , details.filter( Boolean ) , this.button( "devices.remove" , async () => {
			await Transport.send( "passkeys.remove" , { id } );
			await this.showAgain();
		}));
	},

	row( icon , name , details , button ) {
		const row = document.createElement( "li" );
		const mark = document.createElement( "i" );
		mark.className = `bi ${icon}`;
		mark.setAttribute( "aria-hidden" , "true" );
		const words = document.createElement( "div" );
		words.className = "shell-device-words";
		for ( const [ text , look ] of [ [ name , "fw-semibold" ] , ...details.map( ( text ) => [ text , "small text-body-secondary" ] ) ] ) {
			const line = document.createElement( "p" );
			line.className = `mb-0 ${look}`;
			line.textContent = text;
			words.append( line );
		}
		row.append( mark , words );
		if ( button ) {
			// All of them say the same, so a screen reader needs the name too.
			words.firstChild.id = "device-" + Transport.newId();
			button.setAttribute( "aria-describedby" , words.firstChild.id );
			row.append( button );
		}
		return row;
	},

	newButton( text ) {
		const button = document.createElement( "button" );
		button.type = "button";
		button.className = "btn btn-outline-secondary btn-sm";
		button.textContent = Text.get( text );
		return button;
	},

	button( text , work ) {
		const button = this.newButton( text );
		this.onSecondPress( button , text , work );
		return button;
	},

	// onSecondPress runs something that cannot be undone. The first press only asks.
	onSecondPress( button , text , work ) {
		let timer = 0;
		const reset = () => {
			clearTimeout( timer );
			timer = 0;
			button.textContent = Text.get( text );
			button.classList.replace( "btn-outline-danger" , "btn-outline-secondary" );
		};
		button.addEventListener( "click" , () => {
			if ( timer ) {
				reset();
				return Screen.busy( button , work );
			}
			button.textContent = Text.get( "devices.sure" );
			button.classList.replace( "btn-outline-secondary" , "btn-outline-danger" );
			timer = setTimeout( reset , this.SURE );
		});
	},

	// end works at once. The new keys come right after it if this browser can make them,
	// and otherwise at the next start of one that can.
	async end( which ) {
		// Who leaves is what was pressed here, and not what the host makes of it.
		const isMeant = ( { id } ) => which.others === true || id === which.id;
		// One that is not on the list can have the keys of an app all the same.
		const isDue = this.shown.some( ( device ) => !device.is_this && isMeant( device ) && ( !this.holder( device.id ) || device.sites?.length > 0 ) );
		try {
			await Transport.send( "devices.end" , which );
		} catch ( error ) {
			// It signed out by itself in the meantime.
			if ( error.code !== "not_found" ) throw error;
		}
		try {
			if ( Owner.isOpen ) await Owner.renew( ( holder ) => holder.kind === "device" && isMeant( holder ) , [] , isDue );
		} finally {
			await this.show();
		}
	},

	// replaceRecovery shows a new recovery key. The old one ends once the new one is
	// saved. Whoever is not the owner may have none yet.
	async replaceRecovery() {
		const secret = Crypt.random( 32 );
		// Without an answer, the screen promises no help.
		const isHelped = Boolean( Owner.version.list.person ) && await OwnerKey.helps().catch( () => false );
		Recovery.show( secret , async () => {
			await Owner.replaceRecovery( secret );
			Crypt.wipe( secret );
			Recovery.shown = "";
			await Shell.open();
		} , { replaces: Owner.hasRecovery() , isHelped } );
	},
};
