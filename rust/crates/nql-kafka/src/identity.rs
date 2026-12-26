//! A topic's id, which the broker gives each topic it makes: one of the same
//! name made again has another. rust-rdkafka does not wrap the request for it,
//! so this calls librdkafka.

use std::ffi::{c_char, CStr, CString};
use std::ptr::null_mut;
use std::time::Duration;

use rdkafka::bindings as sys;
use rdkafka::consumer::{BaseConsumer, Consumer};

/// What the broker says a topic is.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// It is there; its id, where the broker gives topics ids.
    Is(Option<String>),
    /// There is no topic of the name.
    Gone,
    /// The broker did not say.
    Nothing,
}

/// The id written where a broker has none.
const NO_ID: &str = "AAAAAAAAAAAAAAAAAAAAAA";

pub(crate) fn ask(consumer: &BaseConsumer, topic: &str, wait: Duration) -> Answer {
    let Ok(name) = CString::new(topic) else {
        return Answer::Gone;
    };
    let wait = i32::try_from(wait.as_millis()).unwrap_or(i32::MAX);
    let mut names = [name.as_ptr()];
    let mut error: [c_char; 128] = [0; 128];
    // SAFETY: the client outlives the calls; each object made here is destroyed
    // here, after the last use of what it gave.
    unsafe {
        let client = consumer.client().native_ptr();
        let topics = sys::rd_kafka_TopicCollection_of_topic_names(names.as_mut_ptr(), 1);
        let queue = sys::rd_kafka_queue_new(client);
        let kind = sys::rd_kafka_admin_op_t::RD_KAFKA_ADMIN_OP_DESCRIBETOPICS;
        let options = sys::rd_kafka_AdminOptions_new(client, kind);
        sys::rd_kafka_AdminOptions_set_request_timeout(
            options,
            wait,
            error.as_mut_ptr(),
            error.len(),
        );
        sys::rd_kafka_DescribeTopics(client, topics, options, queue);
        let event = sys::rd_kafka_queue_poll(queue, wait);
        let answer = match event.is_null() {
            true => Answer::Nothing,
            false => answered(event),
        };
        if !event.is_null() {
            sys::rd_kafka_event_destroy(event);
        }
        sys::rd_kafka_AdminOptions_destroy(options);
        sys::rd_kafka_queue_destroy(queue);
        sys::rd_kafka_TopicCollection_destroy(topics);
        answer
    }
}

/// SAFETY: `event` is one that answers a request to describe one topic.
unsafe fn answered(event: *mut sys::rd_kafka_event_t) -> Answer {
    use sys::rd_kafka_resp_err_t as Code;
    let result = sys::rd_kafka_event_DescribeTopics_result(event);
    let failed = sys::rd_kafka_event_error(event) != Code::RD_KAFKA_RESP_ERR_NO_ERROR;
    if result.is_null() || failed {
        return Answer::Nothing;
    }
    let mut count = 0;
    let topics = sys::rd_kafka_DescribeTopics_result_topics(result, &mut count);
    if count != 1 || topics.is_null() {
        return Answer::Nothing;
    }
    let found = *topics;
    let error = sys::rd_kafka_TopicDescription_error(found);
    if !error.is_null() {
        match sys::rd_kafka_error_code(error) {
            Code::RD_KAFKA_RESP_ERR_NO_ERROR => {}
            Code::RD_KAFKA_RESP_ERR_UNKNOWN_TOPIC_OR_PART => return Answer::Gone,
            _ => return Answer::Nothing,
        }
    }
    let id = sys::rd_kafka_TopicDescription_topic_id(found);
    let mut text = null_mut();
    if !id.is_null() {
        text = sys::rd_kafka_Uuid_base64str(id).cast_mut();
    }
    if text.is_null() {
        return Answer::Is(None);
    }
    let id = CStr::from_ptr(text).to_string_lossy().into_owned();
    Answer::Is((id != NO_ID).then_some(id))
}
