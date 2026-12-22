// The start of everything: finds out who is here, and shows what the address
// asks for.
const Shell = {
  async start() {
    await Text.load();
    SignIn.start();
    Setup.start();
    Account.start();
    // A second link opened in the same tab changes only the part after #, and
    // the browser does not load the page again for that.
    addEventListener( "hashchange" , () => { if ( location.pathname === "/_host/sign-in" ) this.open(); } );
    await this.open();
  },

  async open() {
    try { await this.route( location.pathname ); } catch ( error ) { Screen.explain( error ); }
  },

  async route( path ) {
    if ( path === "/_host/sign-in" ) {
      const link = SignIn.fromAddress();
      if ( link ) return SignIn.look( link );
    }

    let me;
    try {
      me = await Transport.send( "session.me" );
    } catch ( error ) {
      if ( error.code === "not_set_up" ) return Screen.show( "not-set-up" );
      if ( error.code === "not_signed_in" ) return Screen.show( "signed-out" );
      throw error;
    }
    Transport.csrf = me.csrf;
    if ( !me.setup_done ) {
      if ( path !== "/_host/setup" ) return location.replace( "/_host/setup" );
      return Setup.show();
    }
    if ( path === "/_host/setup" || path === "/_host/sign-in" ) return location.replace( "/" );

    if ( me.name ) document.getElementById( "bar-name" ).textContent = me.name;
    document.getElementById( "bar" ).hidden = false;
    if ( path === "/_host/account" ) return Screen.show( "account" );
    Screen.show( path === "/" ? "home" : "nothing" );
  },
};

Shell.start().catch( ( error ) => {
  // Without the texts there is nothing to say it with but this.
  console.error( error );
  const box = document.getElementById( "problem" );
  box.textContent = "The host cannot be reached. Load the page again.";
  box.hidden = false;
} );
