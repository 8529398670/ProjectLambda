// The recovery key: 32 bytes on paper. It is written in 14 groups of 4, with a check
// at the end, so that a mistake is noticed before anything is sent.
const Recovery = {
	// Crockford's base32, which leaves out what looks like something else.
	LETTERS: "0123456789ABCDEFGHJKMNPQRSTVWXYZ",
	SIZE: 56,
	// What is shown now, as one text without its groups.
	shown: "",
	// What happens once the person has saved it.
	saved: null,

	start() {
		const on = ( id , work ) => document.getElementById( id ).addEventListener( "click" , ( event ) => work( event.target ) );
		on( "recovery-print" , () => print() );
		on( "recovery-copy" , ( button ) => this.copy( button ) );
		on( "recovery-save" , () => this.save() );
		on( "recovery-saved" , ( button ) => Screen.busy( button , () => this.saved() ) );
		on( "recovery-keep" , () => Shell.open() );
	},

	// check gives the 20 bits that end a key.
	check( secret ) {
		const [ a , b , c ] = Crypt.subkey( secret , "recovery.check" );
		return BigInt( ( a << 16 | b << 8 | c ) >> 4 );
	},

	write( secret ) {
		let bits = 0n;
		for ( const byte of secret ) bits = bits << 8n | BigInt( byte );
		// Four bits are left over. They are always 0.
		bits = ( bits << 20n | this.check( secret ) ) << 4n;
		return Array.from( { length: this.SIZE } , ( _ , at ) => this.LETTERS[ Number( bits >> BigInt( ( this.SIZE - 1 - at ) * 5 ) & 31n ) ] ).join( "" );
	},

	groups( text ) {
		return text.match( /.{4}/g );
	},

	clean( text ) {
		return text.toUpperCase().replace( /[\s-]/g , "" ).replaceAll( "O" , "0" ).replace( /[IL]/g , "1" );
	},

	// isLike says whether a text looks like someone's try at a recovery key.
	isLike( text ) {
		return /^[0-9A-Z]{30,80}$/.test( this.clean( text ) );
	},

	// read gives the 32 bytes, or null if there is a mistake in it.
	read( text ) {
		const letters = Array.from( this.clean( text ) , ( letter ) => this.LETTERS.indexOf( letter ) );
		if ( letters.length !== this.SIZE || letters.includes( -1 ) ) return null;
		const bits = letters.reduce( ( bits , letter ) => bits << 5n | BigInt( letter ) , 0n );
		const secret = Uint8Array.from( { length: 32 } , ( _ , at ) => Number( bits >> BigInt( 24 + ( 31 - at ) * 8 ) & 255n ) );
		return ( bits & 0xffffffn ) === this.check( secret ) << 4n ? secret : null;
	},

	// The page to print.

	address() {
		return `${location.origin}/_host/sign-in#recovery=${this.shown}`;
	},

	date() {
		return new Date().toLocaleDateString( [] , { dateStyle: "long" } );
	},

	// show puts a key on the screen. `replaces` says whether there is one already, which
	// works until this one is saved.
	show( secret , saved , replaces = false ) {
		this.saved = saved;
		for ( const id of [ "recovery-replaces" , "recovery-keep" ] ) document.getElementById( id ).hidden = !replaces;
		this.shown = this.write( secret );
		document.getElementById( "recovery-key" ).replaceChildren( ...this.groups( this.shown ).map( ( group ) => {
			const part = document.createElement( "span" );
			part.textContent = group;
			return part;
		} ) );
		document.getElementById( "recovery-address" ).textContent = location.origin;
		document.getElementById( "recovery-date" ).textContent = this.date();
		const canvas = document.getElementById( "recovery-qr" );
		canvas.setAttribute( "aria-label" , Text.get( "recovery.qr" ) );
		Qr.draw( canvas , this.address() );
		Screen.show( "recovery" );
	},

	copy( button ) {
		return Screen.copy( button , this.groups( this.shown ).join( " " ) , document.getElementById( "recovery-key" ) );
	},

	// save gives the same page as a text file.
	save() {
		const text = [ Text.get( "recovery.paper" ) , location.origin , this.date() , this.groups( this.shown ).join( " " ) , this.address() ].join( "\n\n" );
		const link = document.createElement( "a" );
		link.href = URL.createObjectURL( new Blob( [ text + "\n" ] , { type: "text/plain" } ) );
		link.download = "recovery-key.txt";
		// The shell follows links of its own, and this is none.
		link.addEventListener( "click" , ( event ) => event.stopPropagation() );
		document.body.append( link );
		link.click();
		link.remove();
		setTimeout( () => URL.revokeObjectURL( link.href ) , 60_000 );
	},
};
