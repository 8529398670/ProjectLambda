// The only file in the browser that sends anything to the host's API.

class HostError extends Error {
  constructor( status , error ) {
    super( error.message );
    this.status = status;
    this.code = error.code;
    this.source = error.source;
    this.details = error.details ?? {};
    this.retryAfter = error.retry_after ?? 0;
  }
}

const Transport = {
  // The CSRF token of this session, from session.me.
  csrf: "",

  // send uses a verb and gives its result, or throws a HostError.
  async send( verb , input = {} ) {
    const request = { verb , input };
    if ( this.csrf ) request.csrf = this.csrf;
    let answer , envelope;
    try {
      answer = await fetch( "/_host/api" , {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify( request ),
      } );
    } catch {
      throw new HostError( 0 , { code: "offline" , message: Text.get( "errors.offline" ) , source: "browser" } );
    }
    try { envelope = await answer.json(); } catch { envelope = null; }
    if ( !this.isEnvelope( envelope ) ) {
      throw new HostError( answer.status , { code: "unreachable" , message: Text.get( "errors.unreachable" ) , source: "browser" } );
    }
    if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
    return envelope.result;
  },

  // Anything else did not come from the host, such as a page from Cloudflare.
  isEnvelope( value ) {
    if ( typeof value !== "object" || value === null || Array.isArray( value ) ) return false;
    const parts = [ "result" , "job" , "error" ].filter( ( name ) => name in value );
    return typeof value.status === "number" && typeof value.request_id === "string" && parts.length === 1;
  },
};
