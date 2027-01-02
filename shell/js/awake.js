// Keeps the screen on for a page.
const Awake = {
	// Which page wants it, and what the browser gave for it.
	page: null,
	lock: null,

	start() {
		// A browser takes it back when the tab is hidden.
		document.addEventListener( "visibilitychange" , () => { if ( this.page && !document.hidden ) this.take().catch( () => {} ); } );
	},

	async on( page ) {
		if ( !navigator.wakeLock ) throw Docs.failure( 501 , "not_supported" , "This browser cannot keep the screen on." );
		this.page = page;
		Uses.hold( page , "awake" , () => this.off() );
		try { await this.take(); } catch {
			await this.off();
			throw Docs.failure( 403 , "refused" , "The browser does not keep the screen on now, such as when the battery is low." );
		}
		return {};
	},

	async take() {
		if ( this.lock && !this.lock.released ) return;
		const lock = await navigator.wakeLock.request( "screen" );
		// It can have ended while the browser was asked.
		if ( !this.page ) return lock.release();
		this.lock = lock;
	},

	async off() {
		Uses.release( "awake" );
		const { lock } = this;
		Object.assign( this , { page: null , lock: null } );
		await lock?.release().catch( () => {} );
		return {};
	},
};
