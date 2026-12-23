// Signing in with a link. Opening one only looks at it. The button uses it, so
// a preview in a chat app cannot use it up.
const SignIn = {
	link: null,

	start() {
		document.getElementById( "paste-form" ).addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			const field = document.getElementById( "paste-link" );
			const link = this.read( field.value );
			if ( !link ) return Screen.problem( Text.get( "signed_out.not_a_link" ) );
			Screen.busy( event.submitter ?? event.target.querySelector( "button" ) , async () => {
				await this.look( link );
				field.value = "";
			} );
		} );
		document.getElementById( "sign-in-button" ).addEventListener( "click" , ( event ) => Screen.busy( event.target , () => this.use() ) );
	},

	// fromAddress takes the link out of the address, so it stays neither there nor
	// in the history.
	fromAddress() {
		const link = this.read( location.hash );
		if ( location.hash ) history.replaceState( null , "" , location.pathname );
		return link;
	},

	// read finds the link's secret and the host's fingerprint in a whole link or in
	// the part after #, or gives null. Other names after # are ignored.
	read( text ) {
		const parts = new URLSearchParams( text.trim().replace( /^[^#]*#/ , "" ) );
		const [ secret , host ] = [ parts.get( "link" ) , parts.get( "host" ) ];
		return secret && host ? { secret , host } : null;
	},

	async look( link ) {
		Transport.expect( link.host );
		let found;
		try {
			found = await Transport.send( "links.look" , { link: link.secret } );
		} catch ( error ) {
			if ( error.code !== "not_found" ) throw error;
			return this.bad();
		}
		this.link = link;
		const setup = found.kind === "setup";
		let heading = Text.get( setup ? "sign_in.heading_setup" : "sign_in.heading" );
		if ( found.name ) heading = Text.get( "sign_in.heading_named" , { name: found.name } );
		document.getElementById( "sign-in-heading" ).textContent = heading;
		document.getElementById( "sign-in-body" ).textContent = Text.get( setup ? "sign_in.body_setup" : "sign_in.body" );
		const change = document.getElementById( "sign-in-switch" );
		change.hidden = !found.signed_in_as;
		change.textContent = found.signed_in_as ? Text.get( "sign_in.switch" , { name: found.signed_in_as } ) : "";
		Screen.show( "sign-in" );
	},

	async use() {
		const device = await Device.make();
		let next;
		try {
			( { next } = await Transport.send( "links.use" , { link: this.link.secret , device } ) );
		} catch ( error ) {
			if ( error.code !== "not_found" ) throw error;
			return this.bad();
		}
		await Device.keep( Transport.hostKey() );
		this.link = null;
		// Whoever pasted a link at an address gets that address.
		const asked = location.pathname;
		if ( next === "/" && asked !== "/_host/sign-in" ) next = asked;
		location.replace( next );
	},

	bad() {
		Screen.show( "signed-out" );
		Screen.problem( Text.get( "sign_in.bad_link" ) );
	},
};
