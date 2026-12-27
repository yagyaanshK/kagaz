//! Echo the audio server's original training size. IronRDP 0.11 decodes
//! wPackSize as a whole packet size, then acknowledges only the decoded
//! data length. GNOME checks the original field and closes the channel
//! when those eight header bytes are missing from the acknowledgement.
//! All negotiation, decoding, state transitions and playback stay in
//! IronRDP; only its successful training reply is corrected here.

use ironrdp_core::impl_as_any;
use ironrdp_dvc::{DvcClientProcessor, DvcMessage, DvcProcessor};
use ironrdp_pdu::{gcc::ChannelName, PduResult};
use ironrdp_rdpsnd::client::{Rdpsnd, RdpsndDvc};
use ironrdp_rdpsnd::pdu::{ClientAudioOutputPdu, TrainingConfirmPdu};
use ironrdp_svc::{SvcClientProcessor, SvcMessage, SvcProcessor};

fn confirmation(payload: &[u8], replies: usize) -> Option<ClientAudioOutputPdu> {
    // Called after the library has accepted the packet in its current
    // state. No reply is manufactured for an invalid or unexpected PDU.
    if replies != 1 || payload.len() < 8 || payload[0] != 0x06 {
        return None;
    }
    Some(ClientAudioOutputPdu::TrainingConfirm(TrainingConfirmPdu {
        timestamp: u16::from_le_bytes([payload[4], payload[5]]),
        pack_size: u16::from_le_bytes([payload[6], payload[7]]),
    }))
}

#[derive(Debug)]
pub(super) struct Static(pub Rdpsnd);
impl_as_any!(Static);
impl SvcClientProcessor for Static {}
impl SvcProcessor for Static {
    fn channel_name(&self) -> ChannelName {
        self.0.channel_name()
    }
    fn process(&mut self, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        let replies = self.0.process(payload)?;
        Ok(match confirmation(payload, replies.len()) {
            Some(reply) => vec![reply.into()],
            None => replies,
        })
    }
}

#[derive(Debug)]
pub(super) struct Dynamic(pub RdpsndDvc);
impl_as_any!(Dynamic);
impl DvcClientProcessor for Dynamic {}
impl DvcProcessor for Dynamic {
    fn channel_name(&self) -> &str {
        self.0.channel_name()
    }
    fn start(&mut self, id: u32) -> PduResult<Vec<DvcMessage>> {
        self.0.start(id)
    }
    fn close(&mut self, id: u32) {
        self.0.close(id);
    }
    fn process(&mut self, id: u32, payload: &[u8]) -> PduResult<Vec<DvcMessage>> {
        let replies = self.0.process(id, payload)?;
        Ok(match confirmation(payload, replies.len()) {
            Some(reply) => vec![Box::new(reply)],
            None => replies,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp_core::{decode, encode_vec};
    use ironrdp_rdpsnd::client::RdpsndDvcState;
    use ironrdp_rdpsnd::pdu::{ServerAudioFormatPdu, ServerAudioOutputPdu, TrainingPdu, Version};

    #[test]
    fn static_and_dynamic_channels_echo_the_original_training_fields() {
        let formats = encode_vec(&ServerAudioOutputPdu::AudioFormat(ServerAudioFormatPdu {
            version: Version::V8,
            formats: Vec::new(),
        }))
        .unwrap();
        let mut older = Static(Rdpsnd::new(Box::new(super::super::sound::Silent)));
        let state = RdpsndDvcState::new(Box::new(super::super::sound::Silent));
        let mut newer = Dynamic(state.channel());
        newer.start(7).unwrap();
        older.process(&formats).unwrap();
        newer.process(7, &formats).unwrap();
        for data in [Vec::new(), vec![0; 1016], vec![42; 72]] {
            let payload = encode_vec(&ServerAudioOutputPdu::Training(TrainingPdu { timestamp: 123, data })).unwrap();
            let old = older
                .process(&payload)
                .unwrap()
                .remove(0)
                .encode_unframed_pdu()
                .unwrap();
            let new = encode_vec(newer.process(7, &payload).unwrap().remove(0).as_ref()).unwrap();
            for response in [old, new] {
                let ClientAudioOutputPdu::TrainingConfirm(reply) = decode(&response).unwrap() else {
                    panic!("Expected training reply")
                };
                assert_eq!(reply.timestamp, 123);
                assert_eq!(reply.pack_size, u16::from_le_bytes([payload[6], payload[7]]));
            }
        }
        assert!(confirmation(&[6, 0, 0], 1).is_none());
        assert!(confirmation(&[6; 8], 0).is_none());
    }
}
