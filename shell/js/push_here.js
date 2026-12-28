// Whether this browser shows notifications while the host is not open. The worker shows them, and
// the push service of the browser brings them.
const PushHere = {
	// The address at the push service that the host has of this browser.
	KEPT: "push",

	isChecked: false,

	get isPossible() {
		return SavedPages.isPossible() && "PushManager" in window && "Notification" in window;
	},

	// isOn says whether both the browser and the host know of it.
	get isOn() {
		return this.isPossible && Notification.permission === "granted" && localStorage.getItem( this.KEPT ) !== null;
	},

	async service() {
		await SavedPages.register();
		return ( await navigator.serviceWorker.ready ).pushManager;
	},

	// turnOn has to begin with a press, because browsers ask only then.
	async turnOn( key ) {
		const answer = await Notification.requestPermission();
		if ( answer !== "granted" ) throw new HostError( 0 , { code: "not_allowed" , message: Text.get( "bell.blocked" ) , source: "browser" } );
		await this.subscribe( key );
	},

	async subscribe( key ) {
		const service = await this.service();
		const options = { userVisibleOnly: true , applicationServerKey: key };
		let made;
		try { made = await service.subscribe( options ); } catch ( error ) {
			// The one that is there is for another key.
			if ( error.name !== "InvalidStateError" ) throw error;
			await ( await service.getSubscription() )?.unsubscribe();
			made = await service.subscribe( options );
		}
		const { endpoint , keys } = made.toJSON();
		await Transport.send( "devices.push" , { endpoint , public: keys.p256dh , auth: keys.auth } );
		localStorage.setItem( this.KEPT , endpoint );
	},

	async turnOff() {
		await Transport.send( "devices.stop_push" );
		localStorage.removeItem( this.KEPT );
		await ( await ( await this.service() ).getSubscription() )?.unsubscribe();
	},

	// check is for a browser that got another address since then, or lost it. It is done once.
	async check() {
		if ( this.isChecked || !this.isOn ) return;
		this.isChecked = true;
		const now = await ( await this.service() ).getSubscription();
		if ( now?.endpoint === localStorage.getItem( this.KEPT ) ) return;
		const { can_push , push_key } = await Transport.send( "notices.choices" );
		if ( can_push ) await this.subscribe( push_key );
	},

	forget() {
		this.isChecked = false;
		localStorage.removeItem( this.KEPT );
	},
};
