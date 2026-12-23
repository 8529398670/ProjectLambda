// The devices part of My account: the browsers that are signed in, and the passkeys and
// the recovery key, which this browser knows from the owner's list.
const Devices = {
	// How long a button waits for the second press.
	SURE: 5000,

	start() {
		this.onSecondPress( document.getElementById( "devices-others" ) , "devices.others" , () => this.end( { others: true } ) );
	},

	async show() {
		const { devices } = await Transport.send( "devices.list" );
		const keys = Owner.isOpen ? Owner.version.list.holders.filter( ( { kind } ) => kind !== "device" ) : [];
		document.getElementById( "devices-list" ).replaceChildren( ...devices.map( ( device ) => this.device( device ) ) , ...keys.map( ( key ) => this.key( key ) ) );
		document.getElementById( "devices-others" ).hidden = devices.length < 2;
		document.getElementById( "account-devices" ).hidden = false;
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
		if ( kind === "passkey" ) {
			return this.row( "bi-fingerprint" , name , details , this.button( "devices.remove" , async () => {
				await Owner.renew( ( holder ) => holder.id === id );
				await this.show();
			} ) );
		}
		const button = this.newButton( "devices.replace" );
		button.addEventListener( "click" , () => this.replaceRecovery() );
		return this.row( "bi-life-preserver" , name , details , button );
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
		} );
	},

	// end works at once. The new keys come right after it if this browser can make them,
	// and otherwise at the next start of one that can.
	async end( which ) {
		try {
			await Transport.send( "devices.end" , which );
		} catch ( error ) {
			// It signed out by itself in the meantime.
			if ( error.code !== "not_found" ) throw error;
		}
		try {
			if ( Owner.isOpen ) await Owner.renew();
		} finally {
			await this.show();
		}
	},

	// replaceRecovery shows a new recovery key. The old one ends once the new one is
	// saved.
	replaceRecovery() {
		const secret = Crypt.random( 32 );
		Recovery.show( secret , async () => {
			await Owner.replaceRecovery( secret );
			Crypt.wipe( secret );
			Recovery.shown = "";
			await Shell.open();
		} , true );
	},
};
