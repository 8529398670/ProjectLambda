// Setup: the owner's name and the first instance.
const Setup = {
     start() {
          document.getElementById( "setup-form" ).addEventListener( "submit" , ( event ) => {
               event.preventDefault();
               Screen.busy( event.target.querySelector( "button" ) , () => this.finish() );
          } );
     },

     show() {
          document.getElementById( "setup-instance" ).value = Text.get( "setup.instance_default" );
          Screen.show( "setup" );
          document.getElementById( "setup-name" ).focus();
     },

     async finish() {
          const name = document.getElementById( "setup-name" );
          const instance = document.getElementById( "setup-instance" );
          try {
               await Transport.send( "setup.finish" , { name: name.value , instance: instance.value } );
          } catch ( error ) {
               const field = { name , instance }[ error.details?.field ];
               if ( field ) field.focus();
               throw error;
          }
          location.replace( "/" );
     },
};
