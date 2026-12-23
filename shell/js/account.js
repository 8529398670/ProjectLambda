// My account.
const Account = {
     start() {
          const link = document.getElementById( "device-link" );
          document.getElementById( "device-button" ).addEventListener( "click" , ( event ) => Screen.busy( event.target , () => this.makeLink( event.target ) ) );
          document.getElementById( "device-copy" ).addEventListener( "click" , ( event ) => this.copy( event.target , link ) );
          link.addEventListener( "focus" , () => link.select() );
          document.getElementById( "sign-out-button" ).addEventListener( "click" , ( event ) => Screen.busy( event.target , async () => {
               await Transport.send( "session.sign_out" );
               location.replace( "/" );
          } ) );
     },

     async makeLink( button ) {
          const made = await Transport.send( "session.new_link" );
          document.getElementById( "device-link" ).value = made.link;
          const canvas = document.getElementById( "device-qr" );
          canvas.setAttribute( "aria-label" , Text.get( "account.device_qr" ) );
          Qr.draw( canvas , made.link );
          const time = new Date( made.expires_at ).toLocaleTimeString( [] , { hour: "numeric" , minute: "2-digit" } );
          document.getElementById( "device-ends" ).textContent = Text.get( "account.device_ends" , { time } );
          document.getElementById( "device-result" ).hidden = false;
          button.textContent = Text.get( "account.device_again" );
     },

     async copy( button , link ) {
          try {
               await navigator.clipboard.writeText( link.value );
          } catch {
               // The browser does not allow it here, so the link is at least selected.
               link.focus();
               link.select();
               return;
          }
          button.textContent = Text.get( "account.copied" );
          setTimeout( () => { button.textContent = Text.get( "account.copy" ); } , 2000 );
     },
};
