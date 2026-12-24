package main

import (
	"bytes"
	"encoding/json"
	"net/http"
)

// Failure is an error for the caller, in the form that the host takes.
type Failure struct {
	Status  int             `json:"status"`
	Code    string          `json:"code"`
	Message string          `json:"message"`
	Details json.RawMessage `json:"details,omitempty"`
}

func (failure *Failure) Error() string { return failure.Code + ": " + failure.Message }

// Host is the context of a call, with what it takes to use the host.
type Host struct {
	Address   string `json:"address"`
	Key       string `json:"key"`
	RequestID string `json:"request_id"`
	ActionID  string `json:"action_id"`
}

// Send uses a verb of the host and puts its result into result.
func (host *Host) Send(verb string, input, result any) error {
	body, err := json.Marshal(map[string]any{
		"verb": verb, "input": input,
		"key": host.Key, "request_id": host.RequestID, "action_id": host.ActionID,
	})
	if err != nil {
		return err
	}
	answer, err := http.Post(host.Address, "application/json", bytes.NewReader(body))
	if err != nil {
		return err
	}
	defer answer.Body.Close()
	var envelope struct {
		Status int
		Result json.RawMessage
		Error  *Failure
	}
	if err := json.NewDecoder(answer.Body).Decode(&envelope); err != nil {
		return err
	}
	if envelope.Error != nil {
		envelope.Error.Status = envelope.Status
		return envelope.Error
	}
	return json.Unmarshal(envelope.Result, result)
}

// Doc is a doc, with its fields in Data.
type Doc[T any] struct {
	ID       string `json:"id"`
	Revision int    `json:"revision"`
	Data     T      `json:"data"`
}

// List gives every doc of a collection that this call can open.
func List[T any](host *Host, collection string) ([]Doc[T], error) {
	var docs []Doc[T]
	input := map[string]any{"collection": collection, "limit": 500}
	for {
		var part struct {
			Items []Doc[T]
			Next  string
		}
		if err := host.Send("docs.list", input, &part); err != nil {
			return nil, err
		}
		docs = append(docs, part.Items...)
		if part.Next == "" {
			return docs, nil
		}
		input["cursor"] = part.Next
	}
}
